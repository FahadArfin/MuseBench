use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
pub enum ThemePreset {
    Classic,
    Midnight,
    WarmPaper,
}

impl ThemePreset {
    pub(super) fn value(self) -> Value {
        let (name, font, accent, background, color) = match self {
            Self::Classic => ("Classic", "Arial", "#5168E8", "#FFFFFF", "#172033"),
            Self::Midnight => ("Midnight", "Arial", "#A99BFF", "#172033", "#FFFFFF"),
            Self::WarmPaper => ("Warm paper", "Georgia", "#A34E31", "#FFF4E4", "#402C26"),
        };
        json!({"name":name,"fontFamily":font,"accent":accent,"background":background,"color":color})
    }
}

#[derive(Clone, Copy, Debug)]
pub enum SlideObject {
    Shape,
    Chart,
    Table,
}

impl SlideObject {
    pub(super) fn node(self, id: &str, theme: &Value) -> Value {
        let (kind, width) = match self {
            Self::Shape => ("shape", 320),
            Self::Chart => ("chart", 420),
            Self::Table => ("table", 320),
        };
        let mut node = json!({"id":id,"type":kind,"x":60,"y":140,"width":width,"height":200,
            "rotation":0,"opacity":1,"locked":false,"hidden":false,
            "style":{"fontFamily":theme["fontFamily"].as_str().filter(|v| !v.is_empty()).unwrap_or("Arial"),
                "fontSize":28,"color":theme["color"].as_str().filter(|v| !v.is_empty()).unwrap_or("#172033"),
                "fill":theme["accent"].as_str().filter(|v| !v.is_empty()).unwrap_or("#5168E8")}});
        match self {
            Self::Shape => node["shape"] = "rect".into(),
            Self::Chart => {
                node["chart"] =
                    json!({"type":"bar","labels":["A","B","C"],"values":[2,4,3],"title":"Chart"})
            }
            Self::Table => {
                node["table"] = json!({"columns":["Item","Value"],"rows":[["Example",1]]})
            }
        }
        node
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideDataChange {
    Bar,
    HorizontalBar,
    Line,
    Stack,
    Cluster,
    AddSeries,
    AddPoint,
    AddRow,
}
impl SlideDataChange {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bar => "Bar chart",
            Self::HorizontalBar => "Horizontal bar chart",
            Self::Line => "Line chart",
            Self::Stack => "Stack series",
            Self::Cluster => "Group side by side",
            Self::AddSeries => "Add data series",
            Self::AddPoint => "Add data point",
            Self::AddRow => "Add table row",
        }
    }
    pub(super) fn permitted(self, node: &Value) -> bool {
        use crate::work::limits::{MAX_CHART_POINTS, MAX_TABLE_ROWS};
        match self {
            Self::Bar | Self::HorizontalBar | Self::Line => {
                node["type"] == "chart" && node["chart"]["type"] != self.chart_type()
            }
            Self::Stack | Self::Cluster => {
                node["type"] == "chart" && node["chart"]["type"] != "line"
                    && if self == Self::Stack {
                        node["chart"]["additionalSeries"].is_array() && node["chart"]["grouping"] != "stacked"
                    } else { node["chart"]["grouping"] == "stacked" }
            }
            Self::AddSeries => {
                node["type"] == "chart"
                    && node["chart"]["additionalSeries"].as_array().map_or(0, Vec::len) < 7
                    && node["chart"]["values"].as_array().is_some_and(|values| {
                        values.iter().all(|v| v.as_f64().is_some_and(|n| n.abs() <= 1e12))
                    })
            }
            Self::AddPoint => {
                node["type"] == "chart"
                    && node["chart"]["labels"]
                        .as_array()
                        .is_some_and(|l| l.len() < MAX_CHART_POINTS)
            }
            Self::AddRow => {
                node["type"] == "table"
                    && node["table"]["rows"]
                        .as_array()
                        .is_some_and(|r| r.len() < MAX_TABLE_ROWS)
            }
        }
    }
    fn chart_type(self) -> &'static str {
        match self { Self::Line => "line", Self::HorizontalBar => "horizontalBar", _ => "bar" }
    }
    pub(super) fn apply(self, node: &mut Value) -> Option<()> {
        if !self.permitted(node) {
            return None;
        }
        match self {
            Self::Bar | Self::HorizontalBar | Self::Line => {
                if self == Self::Line { node["chart"].as_object_mut()?.remove("grouping"); }
                node["chart"]["type"] = self.chart_type().into();
            }
            Self::Stack => node["chart"]["grouping"] = "stacked".into(),
            Self::Cluster => { node["chart"].as_object_mut()?.remove("grouping"); }
            Self::AddSeries => {
                let size = node["chart"]["labels"].as_array()?.len();
                let extra = node["chart"].as_object_mut()?.entry("additionalSeries")
                    .or_insert_with(|| json!([])).as_array_mut()?;
                extra.push(json!({"seriesName":format!("Series {}", extra.len() + 2), "values":vec![0;size]}));
            }
            Self::AddPoint => {
                node["chart"]["labels"].as_array_mut()?.push("New".into());
                node["chart"]["values"].as_array_mut()?.push(0.into());
                if let Some(series) = node["chart"]["additionalSeries"].as_array_mut() {
                    for entry in series { entry["values"].as_array_mut()?.push(0.into()); }
                }
            }
            Self::AddRow => {
                let columns = node["table"]["columns"].as_array()?.len();
                node["table"]["rows"]
                    .as_array_mut()?
                    .push(json!(vec![""; columns]));
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod horizontal_chart_tests {
    use super::*;

    #[test]
    fn slide_chart_editing_preserves_column_alignment() {
        use crate::work::{scene::validate_scene_nodes, ValidationContext};
        let mut node = json!({"id":"graph", "type":"chart", "x":0,"y":0,"width":400,"height":200,
            "rotation":0,"opacity":1,"locked":false,"hidden":false,"style":{},
            "chart":{"type":"bar","labels":["A","B"],"values":[-4,8]}});
        for change in [SlideDataChange::AddSeries, SlideDataChange::Stack,
            SlideDataChange::HorizontalBar, SlideDataChange::AddPoint] {
            change.apply(&mut node).unwrap();
        }
        let validated = validate_scene_nodes(&json!([node]), &mut ValidationContext::default()).unwrap();
        assert_eq!(validated[0]["chart"]["grouping"], "stacked");
        assert_eq!(validated[0]["chart"]["additionalSeries"][0]["values"], json!([0,0,0]));
        SlideDataChange::Line.apply(&mut node).unwrap();
        assert!(node["chart"].get("grouping").is_none());
        node["chart"]["additionalSeries"][0]["values"] = json!([1]);
        assert!(validate_scene_nodes(&json!([node]), &mut ValidationContext::default()).is_err());
    }

    #[test]
    fn horizontal_chart_action_preserves_data() {
        let mut node = json!({"type":"chart","chart":{"type":"bar","labels":["A","B"],"values":[-4,8]}});
        assert!(SlideDataChange::HorizontalBar.apply(&mut node).is_some());
        assert_eq!(node["chart"]["type"], "horizontalBar");
        assert_eq!(node["chart"]["values"], json!([-4,8]));
        assert!(SlideDataChange::HorizontalBar.apply(&mut node).is_none());
        assert!(SlideDataChange::Bar.apply(&mut node).is_some());
    }
}

impl super::Slide {
    /// Resolve the authority-issued slide ID only after a successful save.
    /// Every previous slide must still be in order around the insertion.
    pub fn inserted_position(&self, after: &Self) -> Option<usize> {
        if after.order.len() != self.order.len() + 1 {
            return None;
        }
        let position = self.order.iter().zip(after.order.iter())
            .position(|(a,b)| a.id != b.id)
            .unwrap_or(self.order.len());
        let inserted = &after.order[position].id;
        if self.order.iter().any(|row| &row.id == inserted)
            || self.order[position..].iter().zip(&after.order[position + 1..])
                .any(|(a,b)| a.id != b.id)
        {
            return None;
        }
        Some(position)
    }

    /// Keep the next slide in the same position or step back at the end.
    pub fn neighbor_after_removal(&self) -> Option<&str> {
        self.order.get(self.position + 1)
            .or_else(|| self.order.get(self.position.checked_sub(1)?))
            .map(|entry| entry.id.as_str())
    }
}

#[cfg(test)]
mod slide_strip_tests {
    use super::super::{apply, page, Action, DeckAction};
    use serde_json::{json, Value};

    fn deck() -> Value {
        let slides: Vec<_> = (0..12).map(|i| json!({
            "id": format!("slide-{i}"),
            "name": format!("Slide {i}"),
            "notes": format!("Private notes {i}"),
            "hidden": i == 1,
            "background": "#FFFFFF",
            "nodes": []
        })).collect();
        json!({"width":960,"height":540,"slides":slides})
    }

    fn move_hidden(to: usize) -> Action {
        Action::Deck { slide: "slide-1".into(), action: DeckAction::MoveTo(to) }
    }

    #[test]
    fn move_across_pages_keeps_hidden_state_notes_and_order() {
        let mut data = deck();
        let original = data.clone();
        for to in [11, 0, 1] {
            let controls = page("slides", &data, Some("slide-1"), 0).unwrap();
            let action = move_hidden(to);
            assert!(action.permitted(&controls));
            assert_eq!(action.id_count(&controls), 0);
            apply("slides", &mut data, &action, vec![]).unwrap();
            assert_eq!(data["slides"][to], original["slides"][1]);
            let after = page("slides", &data, Some("slide-1"), 0).unwrap();
            assert_eq!(after.slide.unwrap().position, to);
        }
        assert_eq!(data, original);
    }

    #[test]
    fn duplicated_slide_retains_notes_and_asset_links_with_fresh_ids() {
        let mut data = deck();
        data["slides"][7]["nodes"] = json!([{
            "id":"source-picture", "type":"image", "assetId":"asset-picture",
            "x":10, "y":20, "width":50, "height":60, "rotation":0, "opacity":1,
            "locked":false, "hidden":false
        }]);
        let original = data["slides"][7].clone();
        let controls = page("slides", &data, Some("slide-7"), 0).unwrap();
        let duplicate = Action::Deck { slide: "slide-7".into(), action: DeckAction::Duplicate };
        assert!(duplicate.permitted(&controls));
        assert_eq!(duplicate.id_count(&controls), 2);
        apply("slides", &mut data, &duplicate, vec!["copy".into(), "copy-picture".into()]).unwrap();
        let before = controls.slide.unwrap();
        let after = page("slides", &data, Some("slide-7"), 0).unwrap().slide.unwrap();
        assert_eq!(before.inserted_position(&after), Some(8));
        assert_eq!(data["slides"][7], original);
        let mut expected = original;
        expected["id"] = json!("copy");
        expected["nodes"][0]["id"] = json!("copy-picture");
        assert_eq!(data["slides"][8], expected);
    }

    #[test]
    fn selection_tracks_appends_and_removals_but_rejects_unrelated_reorders() {
        let mut data = deck();
        let first = page("slides", &data, Some("slide-0"), 0).unwrap().slide.unwrap();
        let last = page("slides", &data, Some("slide-11"), 0).unwrap().slide.unwrap();
        assert_eq!(first.neighbor_after_removal(), Some("slide-1"));
        assert_eq!(last.neighbor_after_removal(), Some("slide-10"));
        assert_eq!(first.inserted_position(&last), None);
        let add = Action::Deck { slide: "slide-0".into(), action: DeckAction::AddBlank };
        apply("slides", &mut data, &add, vec!["new".into()]).unwrap();
        let after = page("slides", &data, Some("slide-0"), 0).unwrap().slide.unwrap();
        assert_eq!(first.inserted_position(&after), Some(12));
        data["slides"].as_array_mut().unwrap().swap(1, 2);
        let changed = page("slides", &data, Some("slide-0"), 0).unwrap().slide.unwrap();
        assert_eq!(first.inserted_position(&changed), None);
    }

    #[test]
    fn reject_wrong_selection_unchanged_and_out_of_range_moves() {
        let mut data = deck();
        let original = data.clone();
        let other = page("slides", &data, Some("slide-2"), 0).unwrap();
        assert!(!move_hidden(0).permitted(&other));
        let controls = page("slides", &data, Some("slide-1"), 0).unwrap();
        for to in [1, 12, usize::MAX] {
            let action = move_hidden(to);
            assert!(!action.permitted(&controls));
            assert!(apply("slides", &mut data, &action, vec![]).is_none());
            assert_eq!(data, original);
        }
    }
}
