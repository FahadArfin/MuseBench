//! Read-only charts and searchable source rows for validated Work v1 documents.
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{component::{ActiveTheme, button::Button, input::{Input,InputEvent,InputState}}, *};
use musebench_core::{history_find::js_lowercase,work::{document::js_whitespace,json::js_stringify,legacy_artifact::Artifact,legacy_artifact_site::standalone_chart}};
use serde_json::Value;
use std::sync::Arc;

const PAGE:usize=12;
struct Chart {
    label:String,
    calculation:String,
    source:String,
    columns:[String;2],
    points:Vec<[String;2]>,
    light:Arc<Image>,
    dark:Arc<Image>,
}
struct TableRow {
    cells:Vec<String>,
    search:String,
}
pub(crate) struct ArtifactData {
    charts:Vec<Chart>,
    columns:Vec<String>,
    rows:Vec<TableRow>,
    search:Entity<InputState>,
    offset:usize,
    chart_details:Option<(usize,usize)>,
    _subscription:Subscription,
}
impl ArtifactData {
    pub(crate) fn open(artifact:&Artifact,window:&mut Window,cx:&mut App)->Option<Entity<Self>> {
        let value=artifact.value();
        let charts:Vec<_>=value["charts"].as_array()?.iter().enumerate().filter_map(|(index,chart)|{
            let image=|dark| standalone_chart(artifact,index,dark).map(|s|Arc::new(Image::from_bytes(ImageFormat::Svg,s.into_bytes())));
            let unit=chart["unit"].as_str().unwrap_or("");
            let value_label=if unit.is_empty(){"Value".to_owned()}else{format!("Value ({unit})")};
            let points=chart["labels"].as_array()?.iter().zip(chart["values"].as_array()?)
                .map(|(name,value)|[name.as_str().unwrap_or_default().to_owned(),cell_text(value)]).collect();
            let annotation=|key:&str,fallback:&str|chart[key].as_str().filter(|s|!s.is_empty()).unwrap_or(fallback).to_owned();
            Some(Chart{
                calculation:annotation("calculation","Calculation not provided."),
                source:annotation("source","Source not provided."),
                columns:["Label".to_owned(),value_label],points,
                label:format!("{} — {} chart",chart["title"].as_str()?,chart["type"].as_str()?),
                light:image(false)?,dark:image(true)?,
            })
        }).collect();
        let columns:Vec<_>=value["table"]["columns"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        if charts.is_empty() && columns.is_empty(){return None;}
        let rows=value["table"]["rows"].as_array().into_iter().flatten().filter_map(Value::as_array).map(|row|{
            let cells:Vec<_>=row.iter().map(cell_text).collect();
            let search=js_lowercase(&cells.concat());
            TableRow{cells,search}
        }).collect();
        Some(cx.new(|cx|{
            let search=cx.new(|cx|InputState::new(window,cx).placeholder("Filter any column…"));
            let subscription=cx.subscribe_in(&search,window,|this:&mut Self,_,event,_,cx|{
                if matches!(event,InputEvent::Change){this.offset=0;cx.notify();}
            });
            Self{charts,columns,rows,search,offset:0,chart_details:None,_subscription:subscription}
        }))
    }
}
impl Render for ArtifactData {
    fn render(&mut self,_window:&mut Window,cx:&mut Context<Self>)->impl IntoElement {
        let mut panel=div().flex().flex_col().min_w_0().gap_2();
        for (index,chart) in self.charts.iter().enumerate() {
            let image=if cx.theme().is_dark(){&chart.dark}else{&chart.light};
            panel=panel.child(div().id(("artifact.chart",index)).role(Role::Image)
                .aria_label(chart.label.clone()).flex().flex_col().min_w_0()
                .child(chart.label.clone())
                .child(img(image.clone()).w_full().max_w(px(640.)).aspect_ratio(640./292.).object_fit(ObjectFit::Contain)));
            let open=self.chart_details.filter(|(selected,_)|*selected==index);
            let action=if open.is_some(){"Hide calculation, source and values"}else{"Show calculation, source and values"};
            panel=panel.child(Button::new(("artifact.chart.details",index)).label(format!("{action} · {}",chart.label))
                .on_activate(false,cx.listener(move|this,_,_,cx|{
                    this.chart_details=if open.is_some(){None}else{Some((index,0))};cx.notify();
                })));
            if let Some((_,offset))=open{
                let mut table=div().id(("artifact.chart.values",index)).role(Role::Table)
                    .aria_label(format!("Values for {}",chart.label)).flex().flex_col()
                    .child(cells(&chart.columns,0,true));
                for (row,point) in chart.points.iter().enumerate().skip(offset).take(PAGE){
                    table=table.child(cells(point,row+1,false));
                }
                panel=panel.child(chart.calculation.clone()).child(chart.source.clone()).child(table);
                for (id,label,to) in [
                    ("artifact.chart.previous","Previous chart values",offset.checked_sub(PAGE)),
                    ("artifact.chart.next","More chart values",(offset+PAGE<chart.points.len()).then_some(offset+PAGE))
                ]{
                    if let Some(to)=to {
                        panel=panel.child(Button::new((id,index)).label(label).on_activate(false,cx.listener(move|this,_,_,cx|{
                            this.chart_details=Some((index,to));cx.notify();
                        })));
                    }
                }
            }
        }
        if self.columns.is_empty(){return panel;}
        let query=js_lowercase(self.search.read(cx).value().trim_matches(js_whitespace));
        let filtered:Vec<_>=self.rows.iter().filter(|row| row.search.contains(&query)).collect();
        panel=panel.child(Input::new(&self.search).aria_label("Search table"))
            .child(div().id("artifact.data.count").role(Role::Status).child(format!("{} rows",filtered.len())));
        let mut table=div().id("artifact.data.table").role(Role::Table).aria_label("Underlying data")
            .flex().flex_col().min_w_0();
        table=table.child(cells(&self.columns,0,true));
        for (index,row) in filtered.iter().enumerate().skip(self.offset).take(PAGE) {
            table=table.child(cells(&row.cells,index+1,false));
        }
        panel=panel.child(table);
        if filtered.is_empty(){panel=panel.child("No matching rows");}
        let mut controls=div().flex().gap_2();
        for (id,label,to) in [
            ("artifact.data.previous","Previous data rows",self.offset.checked_sub(PAGE)),
            ("artifact.data.next","More data rows",(self.offset+PAGE<filtered.len()).then_some(self.offset+PAGE)),
        ]{
            if let Some(to)=to{
                controls=controls.child(Button::new(id).label(label).on_activate(false,cx.listener(move|this,_,_,cx|{this.offset=to;cx.notify();})));
            }
        }
        panel.child(controls)
    }
}
fn cell_text(value:&Value)->String{
    value.as_str().map(str::to_owned).unwrap_or_else(||js_stringify(value).unwrap_or_default())
}
fn cells(values:&[String],row:usize,header:bool)->Stateful<Div>{
    let mut line=div().id(("artifact.data.row",row)).role(Role::Row).flex();
    for (index,value) in values.iter().enumerate(){
        line=line.child(div().id(("artifact.data.cell",index))
            .role(if header {Role::ColumnHeader} else {Role::Cell}).aria_label(value.clone())
            .flex_1().min_w_0().px_1().child(value.clone()));
    }
    line
}
