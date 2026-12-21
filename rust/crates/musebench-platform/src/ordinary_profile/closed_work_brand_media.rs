use super::*;
struct Logo{plain:Value,catalog:Value,source:HeldBytes,thumbnail:HeldBytes}
fn namespace(kit:&Value)->Result<String>{
    Ok(format!("brand-{:x}",Sha256::digest(kit["id"].as_str().ok_or(Rejected)?.as_bytes())))
}
fn plain(record:&Value)->Value{
    let mut out=json!({});
    for k in ["id","hash","name","mediaType","bytes","storageRef","width","height","duration","origin"]{if let Some(v)=record.get(k){out[k]=v.clone();}}
    out
}
impl OrdinaryWorkLibrary{
    fn fetch_brand_logo(&self,owner:&str,expected:&Value)->Result<Logo>{
        let (_,index)=self.asset_index(owner)?;
        let r=index["assets"].as_array().into_iter().flatten().chain(index["history"].as_array().into_iter().flatten())
            .find(|r|r["id"]==expected["id"]&&r["hash"]==expected["hash"]).ok_or(Rejected)?;
        let hash=r["hash"].as_str().ok_or(Rejected)?;let name=r["storageRef"].as_str().ok_or(Rejected)?;
        if hash.len()!=64||!hash.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()){return Err(Rejected);}
        let ext=match r["mediaType"].as_str(){Some("image/png")=>"png",Some("image/jpeg") if name.ends_with(".jpeg")=>"jpeg",Some("image/jpeg")=>"jpg",Some("image/webp")=>"webp",_=>return Err(Compatibility)};
        if name!=format!("originals/{hash}.{ext}"){return Err(Rejected);}
        let prefix=format!("work/studio/assets/{owner}/assets");
        let file=self.file(&format!("{prefix}/{name}"),32*1024*1024)?;
        if r["bytes"].as_u64()!=Some(file.bytes.len() as u64)||format!("{:x}",Sha256::digest(&file.bytes))!=hash{return Err(Rejected);}
        let thumb=self.file(&format!("{prefix}/thumbnails/{hash}.png"),2*1024*1024)?;
        let dim=|bytes:&[u8],format:image::ImageFormat|image::ImageReader::with_format(std::io::Cursor::new(bytes),format).into_dimensions().ok();
        let(w,h)=dim(&file.bytes,match ext{"png"=>image::ImageFormat::Png,"webp"=>image::ImageFormat::WebP,_=>image::ImageFormat::Jpeg}).ok_or(Rejected)?;
        if w==0||h==0||r["width"].as_u64()!=Some(w as u64)||r["height"].as_u64()!=Some(h as u64)||dim(&thumb.bytes,image::ImageFormat::Png).is_none_or(|(a,b)|a==0||b==0||a>640||b>640){return Err(Rejected);}
        let mut metadata=plain(r);
        if expected["origin"].is_object(){metadata["origin"]=expected["origin"].clone();}
        Ok(Logo{plain:metadata,catalog:plain(r),source:file,thumbnail:thumb})
    }
    pub(super) fn pinned_brand_logos(&self,item:&str,assets:&[Value])->Result<Vec<(HeldBytes,HeldBytes)>>{
        assets.iter().map(|a|{let r=self.fetch_brand_logo(item,a)?;Ok((r.source,r.thumbnail))}).collect()
    }
    pub(super) fn copy_brand_logos(&self,lease:&mut OrdinaryWorkWriteLease,kit:&Value,previous:Option<&Value>,doc:Option<&Value>,saving:bool,current:&dyn Fn()->bool)->Result<Value>{
        let space=namespace(kit)?;
        let dest=if saving{space.as_str()}else{doc.and_then(|v|v["id"].as_str()).filter(|v|work_item_uuid(v)).ok_or(Rejected)?};
        let mut logos=vec![];let mut total=0;
        for id in kit["logos"].as_array().ok_or(Rejected)?{
            if !current(){return Err(Rejected);}
            let stored=previous.filter(|k|k["logoStorageId"]==space&&k["logos"].as_array().is_some_and(|ids|ids.contains(id)))
                .and_then(|k|k["logoAssets"].as_array()).and_then(|v|v.iter().find(|a|a["id"]==*id));
            let logo=if let Some(asset)=stored{self.fetch_brand_logo(&space,asset)?}
                else{let d=doc.ok_or(Rejected)?;let asset=d["assets"].as_array().and_then(|v|v.iter().find(|a|a["id"]==*id)).ok_or(Rejected)?;
                    self.fetch_brand_logo(d["id"].as_str().filter(|v|work_item_uuid(v)).ok_or(Rejected)?,asset)?};
            total+=logo.source.bytes.len()+logo.thumbnail.bytes.len();if total>96*1024*1024{return Err(Compatibility);}logos.push(logo);
        }
        let mut next=kit.clone();next["logos"]=json!([]);next["logoAssets"]=json!([]);next["logoStorageId"]=dest.into();
        if logos.is_empty(){return Ok(next);}
        let (old,mut target)=self.asset_index(dest)?;
        let dirs=media::open_or_create_chain(&lease.held[0],&["studio","assets",dest,"assets"])?;
        let dir=dirs.last().ok_or(Rejected)?;
        let originals=create::child(dir,"originals",false)?;let thumbs=create::child(dir,"thumbnails",false)?;
        let mut pins=vec![];let mut changed=false;
        for logo in logos{
            if !current(){return Err(Rejected);}
            let hash=logo.catalog["hash"].as_str().ok_or(Rejected)?;
            let live=target["assets"].as_array().ok_or(Compatibility)?;
            let pos=live.iter().position(|a|a["hash"]==hash&&a["origin"]=="converted"&&a["deletedAt"].is_null());
            let mut r=if let Some(i)=pos{live[i].clone()}else{
                if live.iter().filter(|a|a["deletedAt"].is_null()).count()>=256{return Err(Compatibility);}
                let mut a=logo.catalog.clone();a["id"]=save::random_uuid()?.into();a["origin"]="converted".into();a
            };
            let storage=r["storageRef"].as_str().and_then(|s|s.strip_prefix("originals/")).ok_or(Rejected)?;
            if storage.contains(['/', '\\'])||!storage.starts_with(hash){return Err(Rejected);}
            pins.push(media::immutable(&originals.file,storage,&logo.source.bytes)?);
            pins.push(media::immutable(&thumbs.file,&format!("{hash}.png"),&logo.thumbnail.bytes)?);
            r["name"]=logo.catalog["name"].clone();let new_id=r["id"].as_str().ok_or(Rejected)?.to_owned();
            if let Some(i)=pos{if r!=target["assets"][i]{target["assets"][i]=r.clone();changed=true;}}
            else{target["assets"].as_array_mut().unwrap().push(r.clone());target["library"][&new_id]=json!({"addedAt":save::utc(),"favorite":false});changed=true;}
            let mut a=plain(&r);if logo.plain["origin"].is_object(){a["origin"]=logo.plain["origin"].clone();}
            next["logos"].as_array_mut().unwrap().push(new_id.clone().into());
            if !next["logoAssets"].as_array().unwrap().iter().any(|a|a["id"]==new_id){next["logoAssets"].as_array_mut().unwrap().push(a);}
        }
        if changed{let bytes=encode(&target,8*1024*1024)?;
            media::publish_reviewed_catalog(lease,&dirs,old,&bytes,current,super::super::super::work_publication::CatalogSlot::Assets)?;
            lease.confirm_verified_publication().map_err(|_|Unknown)?;
        }
        Ok(next)
    }
}
