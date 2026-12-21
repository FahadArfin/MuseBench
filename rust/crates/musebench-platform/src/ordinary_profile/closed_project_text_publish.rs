// Exact existing-file write. Acquire and verify the exclusive target before
// the caller replaces its protected undo with a pending operation. An interruption during an
// in-place write is uncertain; do not start another operation or retry it.
use std::os::windows::{fs::FileExt, io::{AsRawHandle, FromRawHandle}};

pub(super) const MAX_TEXT_BYTES:usize = 64 * 1024;

fn writable_existing(parent:&File,name:&str)->Result<File> {
    let mut wide:Vec<u16>=name.encode_utf16().collect();
    let length=u16::try_from(wide.len()*2).map_err(|_|Unsupported)?;
    let mut unicode=UnicodeString {length,maximum_length:length,buffer:wide.as_mut_ptr()};
    let attributes=ObjectAttributes {
        length:std::mem::size_of::<ObjectAttributes>() as u32,
        root:parent.as_raw_handle(),
        name:&mut unicode,
        attributes:OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security:std::ptr::null_mut(),
        qos:std::ptr::null_mut(),
    };
    let mut handle=std::ptr::null_mut();
    let mut io=IoStatusBlock {status_or_pointer:0,information:0};
    // Access only the retained parent's existing child. No create/truncate,
    // reparse traversal or read/write/delete sharing while publishing.
    let status=unsafe {
        NtCreateFile(&mut handle,1 | 2 | READ_ATTRIBUTES | SYNCHRONIZE,&attributes,
            &mut io,std::ptr::null(),0,0,FILE_OPEN,SYNCHRONOUS_NONALERT | FILE_NON_DIRECTORY,
            std::ptr::null(),0)
    };
    let owned=if !handle.is_null() && handle as isize != -1 {
        Some(unsafe {File::from_raw_handle(handle)})
    } else {None};
    if status!=0 || io.status_or_pointer as i32!=0 || io.information!=1 {
        return Err(Stale);
    }
    owned.ok_or(Stale)
}

fn exact(file:&File,expected:Identity,bytes:&[u8])->Result<()> {
    check_regular(file,expected)?;
    if file.metadata().map_err(|_|Stale)?.len()!=bytes.len() as u64 {return Err(Stale);}
    let mut buffer=[0u8;8192];
    let mut offset=0;
    while offset<bytes.len() {
        let limit=(bytes.len()-offset).min(buffer.len());
        let count=file.seek_read(&mut buffer[..limit],offset as u64).map_err(|_|Stale)?;
        if count==0 || buffer[..count]!=bytes[offset..offset+count] {return Err(Stale);}
        offset+=count;
    }
    check_regular(file,expected)?;
    if file.metadata().map_err(|_|Stale)?.len()!=bytes.len() as u64 {return Err(Stale);}
    Ok(())
}

pub(super) struct Prepared<'a> {
    parent:&'a File, file:File, identity:Identity, parent_id:Identity,
    original:&'a [u8], replacement:&'a [u8], deadline:Instant,
}

// Opening without sharing and checking the preimage happens before the
// protected record changes. The retained handle excludes competing writers.
pub(super) fn prepare<'a>(parent:&'a File,name:&str,expected:Identity,original:&'a [u8],
    replacement:&'a [u8],deadline:Instant)->Result<Prepared<'a>> {
    use crate::services::DocumentPreviewKind;
    let kind=name.rsplit_once('.').and_then(|(_,ext)|crate::services::document_preview_kind(ext));
    if !eligible_name(name)
        || !matches!(kind,Some(DocumentPreviewKind::Text | DocumentPreviewKind::Markdown | DocumentPreviewKind::Html))
        || [original,replacement].iter().any(|bytes|bytes.len()>MAX_TEXT_BYTES
            || bytes.contains(&0) || std::str::from_utf8(bytes).is_err()) {
        return Err(Unsupported);
    }
    if Instant::now()>=deadline {return Err(Stale);}
    check_directory(parent)?;
    let parent_id=file_identity(parent)?;
    let file=writable_existing(parent,name)?;
    exact(&file,expected,original)?;
    if file_identity(parent)?!=parent_id || Instant::now()>=deadline {return Err(Stale);}
    Ok(Prepared {parent,file,identity:expected,parent_id,original,replacement,deadline})
}

#[cfg(test)]
thread_local! { static INTERRUPT_AFTER_ADMISSION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[cfg(test)]
pub(super) fn fixture_interrupt_after_admission() {
    INTERRUPT_AFTER_ADMISSION.with(|flag|flag.set(true));
}

impl Prepared<'_> {
    pub(super) fn publish(self)->Result<Identity> {
        // Recheck the exact held handle and parent before writing. A failure
        // after the protected record was admitted remains an unknown outcome.
        exact(&self.file,self.identity,self.original).map_err(|_|Unknown)?;
        check_directory(self.parent).map_err(|_|Unknown)?;
        if file_identity(self.parent).map_err(|_|Unknown)?!=self.parent_id || Instant::now()>=self.deadline {return Err(Unknown);}
        #[cfg(test)]
        if INTERRUPT_AFTER_ADMISSION.with(|flag|flag.replace(false)) {return Err(Unknown);}
        if self.original==self.replacement {return Ok(self.identity);}
        let published=(|| -> Result<()> {
            let mut offset=0;
            while offset<self.replacement.len() {
                let count=self.file.seek_write(&self.replacement[offset..],offset as u64).map_err(|_|Unknown)?;
                if count==0 {return Err(Unknown);}
                offset+=count;
            }
            self.file.set_len(self.replacement.len() as u64).map_err(|_|Unknown)?;
            self.file.sync_all().map_err(|_|Unknown)?;
            exact(&self.file,self.identity,self.replacement)?;
            check_directory(self.parent)?;
            if file_identity(self.parent)?!=self.parent_id || Instant::now()>=self.deadline {return Err(Unknown);}
            Ok(())
        })();
        published.map_err(|_|Unknown)?;
        Ok(self.identity)
    }
}

#[cfg(test)]
pub(super) fn replace(parent:&File,name:&str,expected:Identity,original:&[u8],
    replacement:&[u8],deadline:Instant)->Result<Identity> {
    prepare(parent,name,expected,original,replacement,deadline)?.publish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::Duration;

    #[test]
    fn managed_text_publisher_checks_exact_identity_bytes_and_undo() {
        let mut nonce=[0u8;16];
        getrandom::fill(&mut nonce).unwrap();
        let path=std::env::temp_dir().join(format!("muse-text-publish-{:x}",
            u128::from_le_bytes(nonce)));
        std::fs::create_dir(&path).unwrap();
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                for name in ["note.md","sibling.md","alias.md"] {
                    let _=std::fs::remove_file(self.0.join(name));
                }
                let _=std::fs::remove_dir(&self.0);
            }
        }
        let fixture=Fixture(path);
        let path=&fixture.0;
        let before="Original 🧭\r\n".as_bytes();
        let after="Revised 月".as_bytes();
        std::fs::write(path.join("note.md"),before).unwrap();
        std::fs::write(path.join("sibling.md"),b"Unrelated").unwrap();
        let parent=std::fs::OpenOptions::new().read(true).share_mode(3)
            // BACKUP_SEMANTICS and OPEN_REPARSE_POINT
            .custom_flags(0x0220_0000).open(path).unwrap();
        check_directory(&parent).unwrap();
        let identity=|name| {
            let file=nt_open_shared(Some(&parent),name,false,true,Some(1)).unwrap();
            file_identity(&file).unwrap()
        };
        let id=identity("note.md");
        let sibling=identity("sibling.md");
        let deadline=||Instant::now()+Duration::from_secs(5);
        assert!(replace(&parent,"note.md",sibling,before,after,deadline()).is_err());
        assert!(replace(&parent,"note.md",id,b"Wrong preimage",after,deadline()).is_err());
        assert!(replace(&parent,"../note.md",id,before,after,deadline()).is_err());
        let held=nt_open_shared(Some(&parent),"note.md",false,true,Some(1)).unwrap();
        assert!(replace(&parent,"note.md",id,before,after,deadline()).is_err());
        drop(held);
        std::fs::hard_link(path.join("note.md"),path.join("alias.md")).unwrap();
        assert!(replace(&parent,"note.md",id,before,after,deadline()).is_err());
        std::fs::remove_file(path.join("alias.md")).unwrap();
        let prepared=prepare(&parent,"note.md",id,before,after,deadline()).unwrap();
        assert!(std::fs::OpenOptions::new().write(true).open(path.join("note.md")).is_err());
        drop(prepared);
        assert_eq!(std::fs::read(path.join("note.md")).unwrap(),before);
        assert!(replace(&parent,"note.md",id,before,after,deadline()).unwrap()==id);
        assert_eq!(std::fs::read(path.join("note.md")).unwrap(),after);
        assert!(replace(&parent,"note.md",id,before,after,deadline()).is_err());
        assert!(replace(&parent,"note.md",id,after,before,deadline()).unwrap()==id);
        assert_eq!(std::fs::read(path.join("note.md")).unwrap(),before);
        assert_eq!(std::fs::read(path.join("sibling.md")).unwrap(),b"Unrelated");
    }
}
