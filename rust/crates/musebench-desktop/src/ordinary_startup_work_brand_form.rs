use super::*;
enum Field{ Name,Colors,Fonts,Style(&'static str,&'static str) }
struct Entry{field:Field,label:String,input:Entity<InputState>,before:String,_watch:Subscription}
pub(super) struct Form{raw:Value,inputs:Vec<Entry>,pub role:&'static str,pub logos:Vec<String>,installed:std::collections::BTreeSet<String>}
fn items(value:&Value)->Vec<String>{value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()}
impl Form{
    pub(super) fn new(raw:Value,window:&mut Window,cx:&mut Context<OrdinaryStartupView>)->Self{
        let mut defs=vec![(Field::Name,"Brand name".into(),raw["name"].as_str().unwrap_or("").into()),(Field::Colors,"Brand colors (comma separated)".into(),items(&raw["colors"]).join(", ")),(Field::Fonts,"Brand fonts (separated by |)".into(),items(&raw["fonts"]).join(" | "))];
        for role in ["heading","body","caption"]{for (key,label) in [("fontFamily","font"),("fontSize","size"),("fontWeight","weight"),("color","color")]{
            let v=&raw["textStyles"][role][key];let before=v.as_str().map(str::to_owned).or_else(||v.as_f64().map(|n|n.to_string())).unwrap_or_default();
            defs.push((Field::Style(role,key),format!("{role} {label}"),before));
        }}
        let inputs=defs.into_iter().map(|(field,label,before)|{
            let input=cx.new(|cx|InputState::new(window,cx).validate(|s,_|s.encode_utf16().count()<=2000));
            input.update(cx,|i,cx|i.set_value(before.clone(),window,cx));
            let watch=cx.subscribe_in(&input,window,|v,_,e,_,cx|if matches!(e,InputEvent::Change){if let Some(p)=&mut v.work.brands{p.preview=None;p.dirty=true;cx.notify();}});
            Entry{field,label,input,before,_watch:watch}
        }).collect();
        let installed=cx.text_system().all_font_names().into_iter().map(|s|s.to_lowercase()).collect();
        Self{logos:items(&raw["logos"]),raw,inputs,role:"heading",installed}
    }
    pub(super) fn kit(&self,cx:&App)->Option<Value>{
        let mut value=self.raw.clone();
        for f in &self.inputs{
            let s=f.input.read(cx).value().to_string();if s==f.before{continue;}
            match f.field{
                Field::Name=>value["name"]=s.into(),
                Field::Colors=>value["colors"]=json!(s.split(',').map(str::trim).filter(|v|!v.is_empty()).collect::<Vec<_>>()),
                Field::Fonts=>value["fonts"]=json!(s.split('|').map(str::trim).filter(|v|!v.is_empty()).collect::<Vec<_>>()),
                Field::Style(role,key)=>{
                    if s.trim().is_empty(){if let Some(style)=value["textStyles"][role].as_object_mut(){style.remove(key);}continue;}
                    value["textStyles"][role][key]=if matches!(key,"fontWeight"|"fontSize"){let n=s.trim().parse::<f64>().ok()?;serde_json::Number::from_f64(n)?.into()}else{s.into()};
                }
            }
        }
        value["logos"]=json!(self.logos);brand_editor::normalize(&value).ok()
    }
    pub(super) fn render(&self,busy:bool,cx:&mut Context<OrdinaryStartupView>)->Div{
        let mut body=div().flex().flex_col().gap_1();
        let mut tabs=div().flex().gap_1();
        for role in ["heading","body","caption"]{tabs=tabs.child(Button::new(SharedString::from(format!("work.brand.role.{role}"))).label(format!("{role} style")).on_activate(busy||role==self.role,cx.listener(move|v,_,_,cx|{if let Some(f)=v.work.brands.as_mut().and_then(|p|p.form.as_mut()){f.role=role;cx.notify();}})));}
        let mut tabs=Some(tabs);
        for (i,f) in self.inputs.iter().enumerate(){
            if i==3{body=body.child(tabs.take().unwrap());}
            if matches!(f.field,Field::Style(role,_) if role!=self.role){continue;}
            body=body.child(div().child(f.label.clone())).child(Input::new(&f.input).aria_label(f.label.clone()).disabled(busy));
        }
        if let Some(kit)=self.kit(cx){
            let mut fonts=items(&kit["fonts"]);for s in kit["textStyles"].as_object().into_iter().flat_map(|m|m.values()){if let Some(v)=s["fontFamily"].as_str(){fonts.push(v.into());}}
            let missing=fonts.into_iter().filter(|s|{let s=s.to_lowercase();!matches!(s.as_str(),"serif"|"sans-serif"|"monospace"|"system-ui"|"cursive"|"fantasy")&&!self.installed.contains(&s)}).collect::<std::collections::BTreeSet<_>>();
            if !missing.is_empty(){let note=format!("Fonts unavailable on this PC: {}",missing.into_iter().collect::<Vec<_>>().join(", "));body=body.child(div().id("work.brand.fonts.missing").role(Role::Status).aria_label(note.clone()).child(note));}
        }
        body
    }
}
