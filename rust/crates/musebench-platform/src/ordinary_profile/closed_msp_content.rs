use super::retained_grant::{new_id, Exchange};
use super::*;
use crate::process::ProcessError;

pub(super) struct RetainedContent {
    reference: String,
    encoding: &'static str,
    hash: String,
    characters: usize,
    chunks: Vec<(usize,String,Option<String>)>,
}
impl RetainedContent {
    pub(super) fn new(text:String, encoding:&'static str, records:Option<usize>)->Exchange<(Self,Value)> {
        if text.len()>32*1024*1024 {return Err(ProcessError::Rejected);}
        let hash=digest(&text);
        let reference=format!("code-content:{}",new_id()?);
        let mut chunks=Vec::new();
        let (mut current,mut characters,mut units)=(String::new(),0usize,0usize);
        for ch in text.chars() {
            if units + ch.len_utf16()>8192 {
                chunks.push((characters,std::mem::take(&mut current),Some(new_id()?)));
                characters+=units;
                units=0;
            }
            current.push(ch);
            units+=ch.len_utf16();
        }
        chunks.push((characters,current,None));
        characters+=units;
        let mut description=json!({"kind":"contentRef","bodyRef":reference,"encoding":encoding,"bytes":text.len(),"characters":characters,"hash":hash});
        if let Some(count)=records { description["records"]=count.into(); }
        Ok((Self{reference,encoding,hash,characters,chunks},description))
    }
    pub(super) fn chunk(&self,params:&Value)->Option<Value>{
        if params["bodyRef"]!=self.reference{return None;}
        let i=match params.get("cursor") {
            None=>0,
            Some(value)=>self.chunks.iter().position(|(_,_,c)|c.as_deref().is_some_and(|s|value==s))?+1,
        };
        let(offset,text,next)=self.chunks.get(i)?;
        Some(json!({"kind":"contentChunk","bodyRef":self.reference,"encoding":self.encoding,"hash":self.hash,"offset":offset,"totalCharacters":self.characters,"text":text,"nextCursor":next}))
    }
}
