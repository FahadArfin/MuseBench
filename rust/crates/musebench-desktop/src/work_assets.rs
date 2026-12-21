//! Native managed assets and brand library. Source stores retain all bytes/history.
#[cfg(test)]
use ::core::prelude::v1::test;
use crate::{
    work_jobs::{identity, WorkAuxCloseState, WorkAuxRequests},
    work_service::WorkServiceHandle,
};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
        Disableable,
    },
    *,
};
use musebench_core::work_protocol::*;
use serde_json::{json, Value};
use std::time::Duration;
fn random_id() -> Result<String, &'static str> {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        return Err("Secure brand identity is unavailable.");
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
/// A bounded no-import parser/decoder receipt is a known rejection. It cannot
/// carry successful document identity or grant authority for another item.
fn import_validation_errors(value: &Value) -> Option<Vec<String>> {
    if value["cancelled"] != false
        || !value["assets"].as_array()?.is_empty()
        || ["itemId", "revision", "document"]
            .iter()
            .any(|key| value.get(*key).is_some())
    {
        return None;
    }
    let errors = value["errors"]
        .as_array()
        .filter(|errors| !errors.is_empty() && errors.len() <= 32)?;
    errors
        .iter()
        .map(|error| {
            let name = error["name"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 240 && !s.chars().any(char::is_control))?;
            let message = error["error"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 1000 && !s.chars().any(char::is_control))?;
            Some(format!("{name}: {message}"))
        })
        .collect()
}
#[derive(Clone, Debug)]
pub struct NativeWorkAsset {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub usage: u64,
    pub usage_known: bool,
    pub missing: bool,
    pub favorite: bool,
}
impl NativeWorkAsset {
    fn parse(v: &Value) -> Result<Self, &'static str> {
        Ok(Self {
            id: identity(&v["id"])?,
            name: v["name"]
                .as_str()
                .filter(|s| s.encode_utf16().count() <= 255 && !s.chars().any(char::is_control))
                .ok_or("Invalid asset name")?
                .into(),
            media_type: v["mediaType"]
                .as_str()
                .filter(|s| s.encode_utf16().count() <= 128)
                .ok_or("Invalid asset type")?
                .into(),
            usage: v["usageCount"].as_u64().unwrap_or(0),
            usage_known: v["usageCount"].as_u64().is_some(),
            missing: v["missing"] == true,
            favorite: v["favorite"] == true,
        })
    }
}
#[derive(Clone, Debug)]
pub struct NativeWorkBrand {
    pub id: String,
    pub name: String,
    pub colors: Vec<String>,
    pub fonts: Vec<String>,
    pub logos: usize,
    source: Value,
}
impl NativeWorkBrand {
    fn parse(v: &Value) -> Result<Self, &'static str> {
        let styles = v["textStyles"]
            .as_object()
            .ok_or("Invalid brand text styles")?;
        if styles.iter().any(|(role, style)| {
            !["heading", "body", "caption"].contains(&role.as_str()) || !style.is_object()
        }) {
            return Err("Invalid brand text style");
        }
        let bounded = |key: &str, max: usize| -> Result<Vec<String>, &'static str> {
            v[key]
                .as_array()
                .filter(|a| a.len() <= max)
                .ok_or("Invalid brand fields")?
                .iter()
                .map(|s| {
                    s.as_str()
                        .filter(|s| {
                            s.encode_utf16().count() <= 100 && !s.chars().any(char::is_control)
                        })
                        .map(str::to_string)
                        .ok_or("Invalid brand field")
                })
                .collect()
        };
        Ok(Self {
            id: identity(&v["id"])?,
            name: v["name"]
                .as_str()
                .filter(|s| {
                    !s.trim().is_empty()
                        && s.encode_utf16().count() <= 200
                        && !s.chars().any(char::is_control)
                })
                .ok_or("Invalid brand name")?
                .into(),
            colors: bounded("colors", 24)?,
            fonts: bounded("fonts", 12)?,
            logos: bounded("logos", 12)?.len(),
            source: v.clone(),
        })
    }
}
/// Source-prepared uncommitted data, never a document save or asset URL grant.
#[derive(Clone, Debug)]
#[allow(
    dead_code,
    reason = "Retained prepared brand payload; actual editor brand-apply integration remains unaccepted"
)]
pub struct NativePreparedBrand {
    pub item_id: String,
    pub kit: Value,
    pub assets: Vec<Value>,
}
pub struct WorkAssetsPanel {
    files: Option<crate::work_files::WorkFiles>,
    requests: WorkAuxRequests,
    item_id: String,
    pub assets: Vec<NativeWorkAsset>,
    pub brands: Vec<NativeWorkBrand>,
    pub status: String,
    started: bool,
    tab_brands: bool,
    rename: Option<Entity<InputState>>,
    selected: Option<String>,
    selected_brand: Option<String>,
    target_asset: Option<String>,
    target_brand: Option<String>,
    brand_inputs: Vec<Entity<InputState>>,
    brand_baseline: Vec<String>,
    brand_values: Vec<String>,
    brand_logos: Vec<String>,
    brand_logo_baseline: Vec<String>,
    pending_brand_form: Option<(Vec<String>, Vec<String>)>,
    subscriptions: Vec<Subscription>,
    logo_page: usize,
    pub prepared_brand: Option<NativePreparedBrand>,
    refresh_brands: bool,
}
impl WorkAssetsPanel {
    pub fn new(service: WorkServiceHandle, item_id: String) -> Self {
        Self {
            files: None,
            requests: WorkAuxRequests::new(service),
            item_id,
            assets: vec![],
            brands: vec![],
            status: String::new(),
            started: false,
            tab_brands: false,
            rename: None,
            selected: None,
            selected_brand: None,
            target_asset: None,
            target_brand: None,
            brand_inputs: vec![],
            brand_baseline: vec![],
            brand_values: vec![],
            brand_logos: vec![],
            brand_logo_baseline: vec![],
            pending_brand_form: None,
            subscriptions: vec![],
            logo_page: 0,
            prepared_brand: None,
            refresh_brands: false,
        }
    }
    pub fn attach_files(
        &mut self,
        host: &crate::host_service::HostHandle,
        profile: std::sync::Arc<musebench_platform::profile::PilotProfile>,
        window: &Window,
    ) -> Result<(), &'static str> {
        self.files = Some(crate::work_files::WorkFiles::new(
            host,
            profile,
            Some(self.item_id.clone()),
            window,
        )?);
        Ok(())
    }
    pub fn set_files_visible(&mut self, visible: bool) {
        if let Some(files) = &mut self.files {
            files.set_visible(visible);
        }
    }
    pub fn poll_files(&mut self, window: &mut Window, cx: &mut App) {
        let value = self.files.as_mut().and_then(|files| files.poll(window, cx));
        if let Some(value) = value {
            self.accept_file_receipt(value);
        }
    }
    fn accept_file_receipt(&mut self, value: Value) {
        if let Some(errors) = import_validation_errors(&value) {
            self.status = format!("Import rejected: {}", errors.join("; "));
            return;
        }
        if value["cancelled"] == true
            || value["canceled"] == true
            || value["assets"].is_array()
                && value["itemId"] == self.item_id
                && value["revision"].as_u64().is_some()
        {
            self.requests.invalidated = true;
            self.status = "Managed asset import confirmed.".into();
        } else {
            self.requests.unknown = true;
            self.status = "Managed asset receipt unknown; do not retry.".into();
        }
    }
    fn pick_assets(&mut self, asset: Option<String>) {
        if self.requests.pending() || self.requests.unknown || self.requests.closing {
            return;
        }
        let Some(files) = &mut self.files else {
            return;
        };
        let command = match asset {
            Some(id) => json!({"type":"relinkAsset","itemId":self.item_id,"assetId":id}),
            None => json!({"type":"importAssets","itemId":self.item_id}),
        };
        files.import(
            "workAsset",
            command,
            &[
                "png", "jpg", "jpeg", "webp", "mp4", "webm", "mov", "mp3", "wav", "m4a",
            ],
        );
    }
    fn brand_dirty(&self) -> bool {
        self.brand_values != self.brand_baseline || self.brand_logos != self.brand_logo_baseline
    }
    pub fn close_state(&self) -> WorkAuxCloseState {
        let mut state = self.requests.close_state();
        if let Some(files) = &self.files {
            state.pending += usize::from(files.busy() && !files.unknown());
            state.unknown |= files.unknown();
        }
        state.dirty = self.brand_dirty();
        state
    }
    pub fn begin_close(&mut self) {
        if let Some(files) = &mut self.files {
            files.begin_close();
        }
        self.requests.begin_close();
    }
    pub fn resume_close(&mut self) -> bool {
        if self
            .files
            .as_mut()
            .is_some_and(|files| !files.resume_close())
        {
            return false;
        }
        self.requests.resume_close()
    }
    pub fn refresh(&mut self) {
        if self.requests.pending() {
            return;
        }
        self.requests.invalidated = false;
        let request = if self.tab_brands {
            WorkRequest::BrandsCommand(WorkBrandCommand::Brands {
                action: Some(WorkBrandAction::List),
                item_id: None,
                brand_id: None,
                kit: None,
            })
        } else {
            WorkRequest::AssetsCommand(WorkAssetCommand::Assets {
                item_id: self.item_id.clone(),
                action: Some(WorkAssetAction::List),
                asset_id: None,
                favorite: None,
            })
        };
        let purpose = if self.tab_brands { "brands" } else { "assets" };
        if let Err(e) = self.requests.submit(request, purpose, false) {
            self.status = e.to_string();
        }
    }
    pub fn show_brands(&mut self, show: bool) {
        self.tab_brands = show;
        self.refresh_brands = true;
        if !self.requests.pending() {
            self.refresh_brands = false;
            self.refresh();
        }
    }
    pub fn asset_action(&mut self, id: &str, action: &str, name: Option<String>) {
        let Some(asset) = self.assets.iter().find(|a| a.id == id) else {
            return;
        };
        let command = match action {
            "remove" if asset.usage_known && asset.usage == 0 => WorkAssetCommand::RemoveAsset {
                item_id: self.item_id.clone(),
                asset_id: id.into(),
            },
            "relink" => WorkAssetCommand::RelinkAsset {
                item_id: self.item_id.clone(),
                asset_id: id.into(),
            },
            "rename" => {
                let Some(name) = name.filter(|n| {
                    !n.trim().is_empty()
                        && n.encode_utf16().count() <= 200
                        && !n.chars().any(char::is_control)
                }) else {
                    self.status = "Enter a name between 1 and 200 characters.".into();
                    return;
                };
                WorkAssetCommand::RenameAsset {
                    item_id: self.item_id.clone(),
                    asset_id: id.into(),
                    name,
                }
            }
            "favorite" => WorkAssetCommand::Assets {
                item_id: self.item_id.clone(),
                action: Some(WorkAssetAction::Favorite),
                asset_id: Some(id.into()),
                favorite: Some(!asset.favorite),
            },
            _ => {
                self.status="Remove current document references before removing this asset. Historical bytes are preserved.".into();
                return;
            }
        };
        if self.submit(WorkRequest::AssetsCommand(command), action) {
            self.target_asset = Some(id.into());
        }
    }
    #[allow(
        dead_code,
        reason = "Retained source intent entrypoint; actual managed picker path uses WorkFiles"
    )]
    pub fn import_assets(&mut self) {
        self.submit(
            WorkRequest::AssetsCommand(WorkAssetCommand::ImportAssets {
                item_id: self.item_id.clone(),
            }),
            "import",
        );
    }
    fn submit(&mut self, request: WorkRequest, purpose: &str) -> bool {
        match self.requests.submit(request, purpose, true) {
            Ok(()) => {
                self.target_asset = None;
                self.target_brand = None;
                self.status = "Waiting for source receipt…".into();
                true
            }
            Err(e) => {
                self.status = e.to_string();
                false
            }
        }
    }
    #[cfg(test)]
    pub fn save_brand(&mut self, name: &str) {
        if name.trim().is_empty()
            || name.encode_utf16().count() > 200
            || name.chars().any(char::is_control)
        {
            self.status = "A brand name is required.".into();
            return;
        }
        let mut kit = if self.tab_brands {
            self.selected_brand
                .as_ref()
                .and_then(|id| self.brands.iter().find(|b| &b.id == id))
                .map(|b| b.source.clone())
        } else {
            None
        }
        .unwrap_or(Value::Null);
        if kit.is_null() {
            let Ok(id) = random_id() else {
                self.status = "Secure brand identity is unavailable.".into();
                return;
            };
            kit = json!({"id":format!("brand-{id}"),"colors":[],"fonts":[],"logos":[],"textStyles":{}});
        }
        kit["name"] = json!(name.trim());
        self.save_brand_kit(kit);
    }
    fn save_brand_kit(&mut self, kit: Value) -> bool {
        let Ok(parsed) = NativeWorkBrand::parse(&kit) else {
            self.status =
                "Invalid brand fields. Choose a name, colors, fonts and managed logos.".into();
            return false;
        };
        if self.submit(
            WorkRequest::BrandsCommand(WorkBrandCommand::Brands {
                action: Some(WorkBrandAction::Save),
                item_id: Some(self.item_id.clone()),
                brand_id: None,
                kit: Some(kit),
            }),
            "brand-save",
        ) {
            self.target_brand = Some(parsed.id);
            true
        } else {
            false
        }
    }
    pub fn prepare_brand(&mut self, id: &str) {
        if !self.brands.iter().any(|b| b.id == id) {
            return;
        }
        if self.submit(
            WorkRequest::BrandsCommand(WorkBrandCommand::Brands {
                action: Some(WorkBrandAction::Prepare),
                item_id: Some(self.item_id.clone()),
                brand_id: Some(id.into()),
                kit: None,
            }),
            "brand-prepare",
        ) {
            self.target_brand = Some(id.into());
            self.prepared_brand = None;
        }
    }
    #[allow(
        dead_code,
        reason = "Retained prepared payload handoff; actual editor brand-apply integration remains unaccepted"
    )]
    pub fn take_prepared_brand(&mut self) -> Option<NativePreparedBrand> {
        self.prepared_brand.take()
    }
    fn prepared_receipt(&self, v: &Value) -> Option<NativePreparedBrand> {
        let kit = NativeWorkBrand::parse(&v["kit"]).ok()?;
        if self.target_brand.as_ref().is_some_and(|id| id != &kit.id)
            || v["kit"]["logoStorageId"] != self.item_id
        {
            return None;
        }
        let assets = v["assets"].as_array().filter(|a| a.len() <= 12)?;
        if v["kit"]["logoAssets"].as_array() != Some(assets) {
            return None;
        }
        let logos = v["kit"]["logos"].as_array()?;
        let logo_ids = logos
            .iter()
            .filter_map(Value::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        if logo_ids.len() != assets.len()
            || assets.iter().any(|a| {
                NativeWorkAsset::parse(a).is_err()
                    || !logos.contains(&a["id"])
                    || !a["hash"]
                        .as_str()
                        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            })
        {
            return None;
        }
        let unique = assets
            .iter()
            .filter_map(|a| a["id"].as_str())
            .collect::<std::collections::BTreeSet<_>>();
        if unique.len() != assets.len() {
            return None;
        }
        Some(NativePreparedBrand {
            item_id: self.item_id.clone(),
            kit: v["kit"].clone(),
            assets: assets.clone(),
        })
    }
    pub fn remove_brand(&mut self, id: &str) {
        if !self.brands.iter().any(|b| b.id == id) {
            return;
        }
        self.submit(
            WorkRequest::BrandsCommand(WorkBrandCommand::Brands {
                action: Some(WorkBrandAction::Remove),
                item_id: None,
                brand_id: Some(id.into()),
                kit: None,
            }),
            "brand-remove",
        );
    }
    fn load_brand_form(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.brand_dirty() {
            self.status =
                "Save or discard the unsaved brand edits before choosing another kit.".into();
            return;
        }
        self.logo_page = 0;
        let kit=id.and_then(|id|self.brands.iter().find(|b|b.id==id)).map(|b|b.source.clone()).unwrap_or(json!({"name":"New brand","colors":["#243e32"],"fonts":["Arial"],"logos":[],"textStyles":{}}));
        self.selected_brand = id.map(str::to_string);
        self.brand_logos = kit["logos"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect();
        self.prepared_brand = None;
        let join = |key: &str| {
            kit[key]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut values = vec![
            kit["name"].as_str().unwrap().to_string(),
            join("colors"),
            join("fonts"),
        ];
        for (role, size, weight) in [
            ("heading", 48, 700),
            ("body", 24, 400),
            ("caption", 16, 400),
        ] {
            let style = &kit["textStyles"][role];
            values.push(
                style["fontSize"]
                    .as_f64()
                    .unwrap_or(size as f64)
                    .to_string(),
            );
            values.push(
                style["fontWeight"]
                    .as_f64()
                    .unwrap_or(weight as f64)
                    .to_string(),
            );
            values.push(style["color"].as_str().unwrap_or("#222222").into());
        }
        self.brand_baseline = values.clone();
        self.brand_values = values.clone();
        self.brand_logo_baseline = self.brand_logos.clone();
        for (input, value) in self.brand_inputs.iter().zip(values) {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }
    fn discard_brand_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.requests.pending() || self.requests.unknown || self.requests.closing {
            return;
        }
        self.brand_values = self.brand_baseline.clone();
        self.brand_logos = self.brand_logo_baseline.clone();
        for (input, value) in self.brand_inputs.iter().zip(self.brand_baseline.clone()) {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.prepared_brand = None;
        self.status = "Unsaved brand edits discarded.".into();
    }
    fn save_brand_form(&mut self, cx: &mut Context<Self>) {
        let values = self
            .brand_inputs
            .iter()
            .map(|i| i.read(cx).value().to_string())
            .collect::<Vec<_>>();
        if values.len() != 12 {
            return;
        }
        let name = values[0].trim();
        if name.is_empty()
            || name.encode_utf16().count() > 200
            || name.chars().any(char::is_control)
        {
            self.status = "A brand name is required (up to 200 characters).".into();
            return;
        }
        let mut kit = self
            .selected_brand
            .as_ref()
            .and_then(|id| self.brands.iter().find(|b| &b.id == id))
            .map(|b| b.source.clone())
            .unwrap_or(Value::Null);
        if kit.is_null() {
            let Ok(id) = random_id() else {
                self.status = "Secure brand identity is unavailable.".into();
                return;
            };
            kit = json!({"id":format!("brand-{id}"),"textStyles":{}});
        }
        kit["name"] = json!(name);
        if kit["colors"].is_null() || self.brand_baseline.get(1) != values.get(1) {
            kit["colors"] = json!(values[1]
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>());
        }
        if kit["fonts"].is_null() || self.brand_baseline.get(2) != values.get(2) {
            kit["fonts"] = json!(values[2]
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>());
        }
        kit["logos"] = json!(self.brand_logos);
        for (index, role) in ["heading", "body", "caption"].into_iter().enumerate() {
            let (Ok(size), Ok(weight)) = (
                values[3 + index * 3].parse::<f64>(),
                values[4 + index * 3].parse::<f64>(),
            ) else {
                self.status = "Enter numeric text size and weight.".into();
                return;
            };
            if !size.is_finite()
                || !(1. ..=1000.).contains(&size)
                || !weight.is_finite()
                || !(100. ..=900.).contains(&weight)
            {
                self.status = "Text size must be 1–1000 and weight 100–900.".into();
                return;
            }
            let column = 3 + index * 3;
            if (column..column + 3).all(|i| self.brand_baseline.get(i) == values.get(i)) {
                continue;
            }
            if kit["textStyles"][role].is_null() {
                kit["textStyles"][role] = json!({});
            }
            if self.brand_baseline.get(column) != values.get(column) {
                kit["textStyles"][role]["fontSize"] = json!(size);
            }
            if self.brand_baseline.get(column + 1) != values.get(column + 1) {
                kit["textStyles"][role]["fontWeight"] = json!(weight);
            }
            if self.brand_baseline.get(column + 2) != values.get(column + 2) {
                kit["textStyles"][role]["color"] = json!(values[5 + index * 3].trim());
            }
        }
        if self.save_brand_kit(kit) {
            self.brand_values = values.clone();
            self.pending_brand_form = Some((values, self.brand_logos.clone()));
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = self.requests.poll() {
            changed = true;
            match result {
                Err(e) => {
                    if self.requests.purpose == "brand-save" {
                        self.pending_brand_form = None;
                    }
                    self.status = e.to_string();
                }
                Ok(v) => match self.requests.purpose.as_str() {
                    "assets" => match v["assets"]
                        .as_array()
                        .filter(|a| a.len() <= 20_000)
                        .ok_or("Invalid asset list")
                        .and_then(|rows| {
                            rows.iter()
                                .map(NativeWorkAsset::parse)
                                .collect::<Result<Vec<_>, _>>()
                        }) {
                        Ok(rows) => {
                            let unique = rows
                                .iter()
                                .map(|a| &a.id)
                                .collect::<std::collections::BTreeSet<_>>();
                            if unique.len() != rows.len() {
                                self.status = "Invalid duplicate asset receipt".into();
                            } else {
                                self.assets = rows;
                                if self
                                    .selected
                                    .as_ref()
                                    .is_some_and(|id| !self.assets.iter().any(|a| &a.id == id))
                                {
                                    self.selected = None;
                                }
                                self.status = format!(
                                    "{} managed assets. Historical sources are retained.",
                                    self.assets.len()
                                );
                            }
                        }
                        Err(e) => self.status = e.into(),
                    },
                    "brands" => match v["kits"]
                        .as_array()
                        .or_else(|| v["brands"].as_array())
                        .filter(|a| a.len() <= 2000)
                        .ok_or("Invalid brand list")
                        .and_then(|rows| {
                            rows.iter()
                                .map(NativeWorkBrand::parse)
                                .collect::<Result<Vec<_>, _>>()
                        }) {
                        Ok(rows) => {
                            self.brands = rows;
                            self.status = format!(
                                "{} brand kits. Logo preparation copies managed assets independently.",
                                self.brands.len()
                            );
                        }
                        Err(e) => self.status = e.into(),
                    },
                    purpose => {
                        let valid = match purpose {
                            "remove" => v["removed"] == true && v["preservedForHistory"] == true,
                            "rename" => NativeWorkAsset::parse(&v)
                                .is_ok_and(|a| Some(&a.id) == self.target_asset.as_ref()),
                            "favorite" => NativeWorkAsset::parse(&v["asset"])
                                .is_ok_and(|a| Some(&a.id) == self.target_asset.as_ref()),
                            "import" | "relink" => {
                                v["cancelled"] == true
                                    || v["canceled"] == true
                                    || v["assets"].is_array()
                                        && (v["assets"].as_array().is_some_and(Vec::is_empty)
                                            || v["itemId"] == self.item_id
                                                && v["revision"].as_u64().is_some())
                            }
                            "brand-save" => NativeWorkBrand::parse(&v)
                                .is_ok_and(|b| Some(&b.id) == self.target_brand.as_ref()),
                            "brand-prepare" => self.prepared_receipt(&v).is_some(),
                            "brand-remove" => v.as_array().is_some_and(|rows| {
                                rows.iter().all(|v| NativeWorkBrand::parse(v).is_ok())
                            }),
                            _ => false,
                        };
                        if valid {
                            if purpose == "brand-prepare" {
                                self.prepared_brand = self.prepared_receipt(&v);
                                self.status="Prepared independent brand assets for this item. Apply through the editor's undoable session.".into();
                                self.requests.invalidated = false;
                            } else {
                                if purpose == "brand-save" {
                                    self.selected_brand = v["id"].as_str().map(str::to_string);
                                    let logos = v["logos"]
                                        .as_array()
                                        .unwrap()
                                        .iter()
                                        .filter_map(|s| s.as_str().map(str::to_string))
                                        .collect::<Vec<_>>();
                                    if let Some((values, submitted_logos)) =
                                        self.pending_brand_form.take()
                                    {
                                        self.brand_baseline = values;
                                        self.brand_logo_baseline = logos.clone();
                                        if self.brand_logos == submitted_logos {
                                            self.brand_logos = logos;
                                        }
                                    }
                                    let brand = NativeWorkBrand::parse(&v).unwrap();
                                    self.brands.retain(|b| b.id != brand.id);
                                    self.brands.push(brand);
                                }
                                self.status =
                                    "Source receipt confirmed. Refreshing managed metadata.".into();
                                self.requests.invalidated = true;
                            }
                        } else {
                            self.requests.malformed_receipt();
                            self.status =
                                "Outcome unknown: invalid asset/brand receipt; do not replay."
                                    .into();
                        }
                    }
                },
            }
        }
        if (self.requests.invalidated || self.refresh_brands)
            && !self.requests.pending()
            && !self.requests.closing
        {
            self.refresh_brands = false;
            self.refresh();
            changed = true;
        }
        changed
    }
}
impl Render for WorkAssetsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.started {
            self.started = true;
            self.rename = Some(
                cx.new(|cx| InputState::new(window, cx).placeholder("Asset or new brand name")),
            );
            for label in [
                "Brand name",
                "Palette colors (comma separated)",
                "Fonts (comma separated)",
                "Heading size",
                "Heading weight",
                "Heading color",
                "Body size",
                "Body weight",
                "Body color",
                "Caption size",
                "Caption weight",
                "Caption color",
            ] {
                let index = self.brand_inputs.len();
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(label));
                self.subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this, input, event, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            if let Some(value) = this.brand_values.get_mut(index) {
                                *value = input.read(cx).value().to_string();
                            }
                            this.prepared_brand = None;
                            cx.notify();
                        }
                    },
                ));
                self.brand_inputs.push(input);
            }
            self.load_brand_form(None, window, cx);
            self.refresh();
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                if this
                    .update_in(cx, |this, _, cx| {
                        if this.poll() {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            })
            .detach();
        }
        let busy = self.requests.pending()
            || self.requests.unknown
            || self.requests.closing
            || self
                .files
                .as_ref()
                .is_some_and(|files| files.busy() || files.unknown());
        let weak = cx.entity().downgrade();
        let count = if self.tab_brands {
            self.brands.len()
        } else {
            self.assets.len()
        };
        let list = uniform_list("work.assets.rows", count, move |range, _, cx| {
            weak.update(cx, |this, cx| {
                range
                    .map(|i| {
                        if this.tab_brands {
                            let b = this.brands[i].clone();
                            let id = b.id.clone();
                            let edit_id = id.clone();
                            let prepare_id = id.clone();
                            div()
                                .h(px(140.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(format!(
                                    "{} · {} colors · {} fonts · {} logos",
                                    b.name,
                                    b.colors.len(),
                                    b.fonts.len(),
                                    b.logos
                                ))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "work.brand.edit.{edit_id}"
                                    )))
                                    .label("Edit brand")
                                    .disabled(busy || this.brand_dirty())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.load_brand_form(Some(&edit_id), window, cx);
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "work.brand.prepare.{prepare_id}"
                                    )))
                                    .label("Prepare for this item")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.prepare_brand(&prepare_id);
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "work.brand.remove.{id}"
                                    )))
                                    .label("Remove brand")
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_brand(&id);
                                        cx.notify();
                                    })),
                                )
                                .into_any_element()
                        } else {
                            let a = this.assets[i].clone();
                            let id = a.id.clone();
                            let favorite = id.clone();
                            let relink = id.clone();
                            let remove = id.clone();
                            div()
                                .h(px(116.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "work.asset.select.{id}"
                                    )))
                                    .label(a.name)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected = Some(id.clone());
                                        cx.notify();
                                    })),
                                )
                                .child(format!(
                                    "{} · {} references{}",
                                    a.media_type,
                                    a.usage,
                                    if a.missing { " · Source missing" } else { "" }
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "work.asset.favorite.{favorite}"
                                            )))
                                            .label(if a.favorite {
                                                "Unfavorite"
                                            } else {
                                                "Favorite"
                                            })
                                            .disabled(busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.asset_action(&favorite, "favorite", None);
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "work.asset.relink.{relink}"
                                            )))
                                            .label("Relink")
                                            .disabled(busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pick_assets(Some(relink.clone()));
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "work.asset.remove.{remove}"
                                            )))
                                            .label("Remove")
                                            .disabled(busy || !a.usage_known || a.usage > 0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.asset_action(&remove, "remove", None);
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .into_any_element()
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .h_full();
        let mut brand_form = div()
            .id("work.brand.form")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(340.))
            .overflow_y_scroll();
        if self.tab_brands {
            for (index, label) in [
                "Brand name",
                "Palette colors (comma separated)",
                "Fonts (comma separated)",
                "Heading size",
                "Heading weight",
                "Heading color",
                "Body size",
                "Body weight",
                "Body color",
                "Caption size",
                "Caption weight",
                "Caption color",
            ]
            .into_iter()
            .enumerate()
            {
                brand_form = brand_form.child(
                    div().flex().gap_2().items_center().child(label).child(
                        Input::new(&self.brand_inputs[index])
                            .aria_label(label)
                            .disabled(busy),
                    ),
                );
            }
            let mut choices = self
                .assets
                .iter()
                .filter(|a| {
                    ["image/png", "image/jpeg", "image/webp"].contains(&a.media_type.as_str())
                })
                .map(|a| (a.id.clone(), a.name.clone()))
                .collect::<std::collections::BTreeMap<_, _>>();
            if let Some(brand) = self
                .selected_brand
                .as_ref()
                .and_then(|id| self.brands.iter().find(|b| &b.id == id))
            {
                if let Some(assets) = brand.source["logoAssets"].as_array() {
                    for asset in assets {
                        if let Ok(a) = NativeWorkAsset::parse(asset) {
                            choices.entry(a.id).or_insert(a.name);
                        }
                    }
                }
            }
            brand_form = brand_form
                .child("Managed logos (independent copies are made when saving/preparing)");
            const LOGO_PAGE_SIZE: usize = 32;
            let last_page = choices.len().saturating_sub(1) / LOGO_PAGE_SIZE;
            self.logo_page = self.logo_page.min(last_page);
            brand_form = brand_form.child(
                div()
                    .flex()
                    .gap_2()
                    .child(format!(
                        "Logo choices | page {} of {} | {} available",
                        self.logo_page + 1,
                        last_page + 1,
                        choices.len()
                    ))
                    .child(
                        Button::new("work.brand.logos.previous")
                            .label("Previous logos")
                            .disabled(busy || self.logo_page == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.logo_page = this.logo_page.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("work.brand.logos.next")
                            .label("Next logos")
                            .disabled(busy || self.logo_page >= last_page)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.logo_page += 1;
                                cx.notify();
                            })),
                    ),
            );
            for (id, name) in choices
                .into_iter()
                .skip(self.logo_page * LOGO_PAGE_SIZE)
                .take(LOGO_PAGE_SIZE)
            {
                let included = self.brand_logos.contains(&id);
                brand_form = brand_form.child(
                    Button::new(SharedString::from(format!("work.brand.logo.{id}")))
                        .label(format!(
                            "{} {name}",
                            if included {
                                "Remove logo:"
                            } else {
                                "Use logo:"
                            }
                        ))
                        .disabled(busy || !included && self.brand_logos.len() >= 12)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(index) = this.brand_logos.iter().position(|a| a == &id) {
                                this.brand_logos.remove(index);
                            } else if this.brand_logos.len() < 12 {
                                this.brand_logos.push(id.clone());
                            }
                            this.prepared_brand = None;
                            cx.notify();
                        })),
                );
            }
            brand_form = brand_form
                .child("Font availability is checked when the editor applies a prepared kit.")
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("work.brand.save")
                                .label("Save brand kit")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_brand_form(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("work.brand.new")
                                .label("New brand")
                                .disabled(busy || self.brand_dirty())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.load_brand_form(None, window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("work.brand.discard")
                                .label("Discard brand edits")
                                .disabled(busy || !self.brand_dirty())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.discard_brand_form(window, cx);
                                    cx.notify();
                                })),
                        ),
                );
        }
        div()
            .id("work.assets.panel")
            .role(Role::Group)
            .aria_label("Work assets and brands")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child("Work assets and brands")
            .child(self.files.as_ref().map(|files|files.status.clone()).unwrap_or_default())
            .child(self.status.clone()).child(if self.brand_dirty() {"Unsaved brand edits. Save or discard before closing or choosing another kit."}else{""}).child(if self.requests.unknown {"An earlier operation has an unknown outcome. Mutating actions remain blocked; native recovery must reconcile it without replay."}else{""})
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("work.assets.tab")
                            .label("Assets")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_brands(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("work.brands.tab")
                            .label("Brands")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_brands(true);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("work.assets.refresh")
                            .label("Refresh")
                            .disabled(self.requests.pending())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("work.assets.import")
                            .label("Import assets")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pick_assets(None);
                                cx.notify();
                            })),
                    ),
            )
            .child(Input::new(self.rename.as_ref().unwrap()).accessibility_id("work.assets.name"))
            .child(
                div().flex().gap_2().child(
                    Button::new("work.asset.rename")
                        .label("Rename selected asset")
                        .disabled(busy || self.selected.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(id) = this.selected.clone() {
                                let name =
                                    this.rename.as_ref().map(|n| n.read(cx).value().to_string());
                                this.asset_action(&id, "rename", name);
                            }
                            cx.notify();
                        })),
                ),
            )
            .children(if self.tab_brands {
                vec![brand_form.into_any_element()]
            } else {
                vec![]
            })
            .child(
                div()
                    .id("work.assets.list")
                    .flex_1()
                    .min_h_0()
                    .role(Role::List)
                    .aria_label(if self.tab_brands {
                        "Brand kits"
                    } else {
                        "Managed assets"
                    })
                    .child(list),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn confirmed_decoder_rejection_allows_later_valid_import_and_unknown_stays_fenced() {
        let (service, _endpoint) = crate::work_service::channel("decoder-rejection".into());
        let mut panel = super::WorkAssetsPanel::new(service, "item-1".into());
        panel.accept_file_receipt(serde_json::json!({"assets":[],"errors":[{"name":"corrupt.png","error":"Invalid image"}],"cancelled":false}));
        assert!(!panel.close_state().unknown);
        assert!(panel.status.contains("Invalid image"));
        panel.accept_file_receipt(serde_json::json!({"assets":[{"id":"asset-1"}],"itemId":"item-1","revision":1,"errors":[],"cancelled":false}));
        assert!(!panel.close_state().unknown);
        assert!(panel.requests.invalidated);
        panel.accept_file_receipt(
            serde_json::json!({"assets":[{"id":"foreign"}],"itemId":"foreign-item","revision":2}),
        );
        assert!(panel.close_state().unknown);
        panel.accept_file_receipt(serde_json::json!({"assets":[],"errors":[{"name":"corrupt.png","error":"Invalid image"}],"cancelled":false}));
        assert!(
            panel.close_state().unknown,
            "A later known rejection cannot clear a genuine earlier unknown"
        );
    }
    #[test]
    fn malformed_or_foreign_no_import_errors_never_authorize_recovery() {
        for value in [
            serde_json::json!({"assets":[],"errors":[],"cancelled":false}),
            serde_json::json!({"assets":[],"errors":[{"name":"x.png","error":"invalid"}],"itemId":"foreign","cancelled":false}),
            serde_json::json!({"assets":[],"errors":[{"name":"x.png","error":"bad\nmessage"}],"cancelled":false}),
        ] {
            assert!(super::import_validation_errors(&value).is_none());
        }
    }
    use super::*;
    use crate::work_service::{channel, WorkServiceError};
    use ::core::prelude::v1::test;
    fn asset() -> Value {
        json!({"id":"asset-1","name":"Original","mediaType":"image/png","usageCount":2,"favorite":false})
    }
    #[test]
    fn used_asset_remove_is_rejected_before_dispatch() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        p.assets.push(NativeWorkAsset::parse(&asset()).unwrap());
        p.asset_action("asset-1", "remove", None);
        assert!(e.try_recv().is_none());
    }
    #[test]
    fn false_history_preservation_receipt_is_unknown() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        let mut a = asset();
        a["usageCount"] = json!(0);
        p.assets.push(NativeWorkAsset::parse(&a).unwrap());
        p.asset_action("asset-1", "remove", None);
        let c = e.try_recv().unwrap();
        e.complete(
            c.ticket,
            Ok(json!({"removed":true,"preservedForHistory":false})),
        )
        .unwrap();
        p.poll();
        assert!(p.close_state().unknown);
        assert_eq!(p.assets.len(), 1);
    }
    #[test]
    fn relink_dispatch_contains_only_bound_item_asset_and_close_waits() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        p.assets.push(NativeWorkAsset::parse(&asset()).unwrap());
        p.asset_action("asset-1", "relink", None);
        let c = e.try_recv().unwrap();
        assert_eq!(
            serde_json::to_value(&c.request).unwrap(),
            json!({"method":"work.assets.command","params":{"type":"relinkAsset","itemId":"item-1","assetId":"asset-1"}})
        );
        p.begin_close();
        assert_eq!(p.close_state().pending, 1);
        e.complete(c.ticket, Err(WorkServiceError::Unknown))
            .unwrap();
        p.poll();
        assert_eq!(p.close_state().pending, 0);
        assert!(p.close_state().unknown);
    }
    #[test]
    fn renamed_asset_receipt_must_match_requested_asset() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        p.assets.push(NativeWorkAsset::parse(&asset()).unwrap());
        p.asset_action("asset-1", "rename", Some("Renamed".into()));
        let c = e.try_recv().unwrap();
        let mut wrong = asset();
        wrong["id"] = json!("foreign-asset");
        e.complete(c.ticket, Ok(wrong)).unwrap();
        p.poll();
        assert!(p.close_state().unknown);
        assert!(e.try_recv().is_none());
    }
    #[test]
    fn tab_change_while_pending_preserves_request_then_loads_new_tab() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        p.refresh();
        let c = e.try_recv().unwrap();
        p.show_brands(true);
        assert!(e.try_recv().is_none());
        e.complete(c.ticket, Ok(json!({"assets":[asset()]})))
            .unwrap();
        p.poll();
        assert!(matches!(
            e.try_recv().unwrap().request,
            WorkRequest::BrandsCommand(_)
        ));
        assert_eq!(p.assets.len(), 1);
    }
}

#[cfg(test)]
mod additional_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    use serde_json::json;
    #[test]
    fn absent_usage_never_means_unreferenced() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        p.assets.push(
            NativeWorkAsset::parse(
                &json!({"id":"asset-1","name":"source","mediaType":"image/png"}),
            )
            .unwrap(),
        );
        p.asset_action("asset-1", "remove", None);
        assert!(e.try_recv().is_none());
    }
}

#[cfg(test)]
mod brand_edit_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    #[test]
    fn saved_brand_rename_preserves_palette_fonts_logos_and_styles() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        let kit = json!({"id":"existing-brand","name":"Original","colors":["#123456"],"fonts":["Arial"],"logos":["owned-logo"],"textStyles":{"heading":{"fontSize":42}},"logoStorageId":"brand-storage","logoAssets":[]});
        p.brands.push(NativeWorkBrand::parse(&kit).unwrap());
        p.tab_brands = true;
        p.selected_brand = Some("existing-brand".into());
        p.save_brand("Renamed");
        let c = e.try_recv().unwrap();
        let request = serde_json::to_value(c.request).unwrap();
        assert_eq!(request["params"]["kit"]["id"], "existing-brand");
        assert_eq!(request["params"]["kit"]["name"], "Renamed");
        for key in ["colors", "fonts", "logos", "textStyles", "logoStorageId"] {
            assert_eq!(request["params"]["kit"][key], kit[key]);
        }
    }
}

#[cfg(test)]
mod brand_prepare_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    #[test]
    fn valid_prepared_brand_receipt_does_not_commit_document_or_claim_applied() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        p.requests
            .submit(
                WorkRequest::BrandsCommand(WorkBrandCommand::Brands {
                    action: Some(WorkBrandAction::Prepare),
                    item_id: Some("item-1".into()),
                    brand_id: Some("brand-1".into()),
                    kit: None,
                }),
                "brand-prepare",
                true,
            )
            .unwrap();
        let c = e.try_recv().unwrap();
        e.complete(c.ticket,Ok(json!({"kit":{"id":"brand-1","name":"Prepared brand","colors":["#123456"],"fonts":["Arial"],"logos":[],"textStyles":{},"logoStorageId":"item-1","logoAssets":[]},"assets":[]}))).unwrap();
        p.poll();
        assert!(!p.close_state().unknown);
        assert!(p.status.contains("Prepared"));
        assert!(!p.status.contains("applied"));
        assert!(e.try_recv().is_none());
    }
}

#[cfg(test)]
mod brand_prepare_negative_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    #[test]
    fn foreign_prepared_brand_receipt_cannot_claim_current_item() {
        let (h, e) = channel("g".into());
        let mut p = WorkAssetsPanel::new(h, "item-1".into());
        p.requests
            .submit(
                WorkRequest::BrandsCommand(WorkBrandCommand::Brands {
                    action: Some(WorkBrandAction::Prepare),
                    item_id: Some("item-1".into()),
                    brand_id: Some("brand-1".into()),
                    kit: None,
                }),
                "brand-prepare",
                true,
            )
            .unwrap();
        let c = e.try_recv().unwrap();
        e.complete(c.ticket,Ok(json!({"kit":{"id":"brand-1","name":"Wrong item","colors":[],"fonts":[],"logos":[],"textStyles":{},"logoStorageId":"foreign-item","logoAssets":[]},"assets":[]}))).unwrap();
        p.poll();
        assert!(p.close_state().unknown);
        assert!(e.try_recv().is_none());
    }
}

#[cfg(test)]
mod brand_form_lifecycle_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    #[gpui_kit::test]
    fn native_brand_input_edit_is_dirty_before_close(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, _endpoint) = channel("g".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = WorkAssetsPanel::new(handle, "item-1".into());
                let _ = panel.render(window, cx);
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<WorkAssetsPanel>().unwrap()
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.brand_inputs[0].update(cx, |input, cx| {
                    input.replace_all("Unsaved brand", window, cx)
                });
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.begin_close();
                assert!(
                    panel.close_state().dirty,
                    "actual native input edits must fence close"
                );
            })
        });
    }
    #[gpui_kit::test]
    fn native_brand_edit_cannot_be_replaced_by_new_or_other_kit(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, endpoint) = channel("g".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = WorkAssetsPanel::new(handle, "item-1".into());
                let _ = panel.render(window, cx);
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<WorkAssetsPanel>().unwrap()
        });
        let initial = endpoint.try_recv().unwrap();
        endpoint
            .complete(initial.ticket, Ok(json!({"assets":[]})))
            .unwrap();
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.poll();
                panel.brand_inputs[0].update(cx, |input, cx| {
                    input.replace_all("Unsaved brand", window, cx)
                });
            })
        });
        cx.run_until_parked();
        cx.update(|window, cx| panel.update(cx, |panel, cx| {
            panel.brands.push(NativeWorkBrand::parse(&json!({"id":"other","name":"Other","colors":[],"fonts":[],"logos":[],"textStyles":{}})).unwrap());
            panel.load_brand_form(Some("other"), window, cx);
            assert_eq!(panel.brand_inputs[0].read(cx).value().as_str(), "Unsaved brand");
            assert_eq!(panel.selected_brand, None);
            panel.load_brand_form(None, window, cx);
            assert_eq!(panel.brand_inputs[0].read(cx).value().as_str(), "Unsaved brand");
            panel.brand_logos.push("logo-edited-locally".into());
            panel.discard_brand_form(window, cx);
            assert!(!panel.close_state().dirty);
            assert!(panel.brand_logos.is_empty());
            assert_eq!(panel.brand_inputs[0].read(cx).value().as_str(), "New brand");
            panel.load_brand_form(Some("other"), window, cx);
            assert_eq!(panel.selected_brand.as_deref(), Some("other"));
            assert_eq!(panel.brand_inputs[0].read(cx).value().as_str(), "Other");
            assert!(endpoint.try_recv().is_none(), "explicit local discard must not invent persistence");
        }));
    }
}

#[cfg(test)]
mod brand_form_receipt_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    #[gpui_kit::test]
    fn native_brand_save_clears_local_dirty_only_after_valid_source_receipt(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (handle, endpoint) = channel("g".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = WorkAssetsPanel::new(handle, "item-1".into());
                let _ = panel.render(window, cx);
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<WorkAssetsPanel>().unwrap()
        });
        let initial = endpoint.try_recv().unwrap();
        endpoint
            .complete(initial.ticket, Ok(json!({"assets":[]})))
            .unwrap();
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.poll();
                panel.brand_inputs[0]
                    .update(cx, |input, cx| input.replace_all("Saved name", window, cx));
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.save_brand_form(cx);
                assert!(
                    panel.close_state().dirty,
                    "submitting a save is not persistence acknowledgment"
                );
            })
        });
        let command = endpoint.try_recv().unwrap();
        let request = serde_json::to_value(command.request).unwrap();
        endpoint
            .complete(command.ticket, Ok(request["params"]["kit"].clone()))
            .unwrap();
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.poll();
                assert!(
                    !panel.close_state().dirty,
                    "matching source receipt acknowledges exactly the submitted form"
                );
            })
        });
    }
}

#[cfg(test)]
mod brand_form_logo_tests {
    use super::*;
    use crate::work_service::channel;
    use ::core::prelude::v1::test;
    #[test]
    fn local_logo_selection_is_dirty_without_document_or_source_write() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkAssetsPanel::new(handle, "item-1".into());
        panel.brand_logos.push("managed-logo".into());
        assert!(panel.close_state().dirty);
        assert!(endpoint.try_recv().is_none());
    }
}
