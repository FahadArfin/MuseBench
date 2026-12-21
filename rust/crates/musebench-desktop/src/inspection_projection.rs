use serde::Serialize;
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedControl {
    pub id: String,
    pub role: String,
    pub label: String,
    pub visible: bool,
    pub browser_boundary: bool,
    pub disabled: bool,
    pub selected: bool,
    pub bounds: Value,
}
impl InspectedControl {
    pub fn new(id: &str, role: &str, label: &str, visible: bool, browser_boundary: bool) -> Self {
        Self {
            id: id.into(),
            role: role.into(),
            label: label.into(),
            visible,
            browser_boundary,
            disabled: false,
            selected: false,
            bounds: json!({"x":0,"y":0,"width":0,"height":0}),
        }
    }
}
pub fn inspect_window(
    generation: &str,
    revision: u64,
    headings: Vec<String>,
    controls: Vec<InspectedControl>,
    selection: Value,
    bounds: [f64; 4],
) -> Value {
    json!({"windowGeneration":generation,"revision":revision,"theme":"dark","headings":headings.into_iter().take(40).collect::<Vec<_>>(),"controls":controls.into_iter().filter(|n|n.visible&&!n.browser_boundary).take(160).collect::<Vec<_>>(),"selection":selection,"bounds":{"x":bounds[0],"y":bounds[1],"width":bounds[2],"height":bounds[3]},"viewport":{"width":bounds[2],"height":bounds[3]}})
}
