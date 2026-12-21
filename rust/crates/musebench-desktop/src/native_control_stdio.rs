use musebench_platform::ordinary_profile::{
    OrdinaryControlCompanion, OrdinaryControlPeer, OrdinaryControlTarget,
};
use std::{path::Path, sync::Arc};

mod parent_lifetime {
    use std::{
        ffi::c_void,
        mem::size_of,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };
    #[repr(C)]
    struct BasicInfo {
        reserved: *mut c_void,
        peb: *mut c_void,
        reserved2: [*mut c_void; 2],
        pid: usize,
        parent: usize,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process: *mut c_void,
            class: u32,
            info: *mut c_void,
            len: u32,
            returned: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
        fn GetProcessTimes(
            handle: *mut c_void,
            created: *mut u64,
            exited: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
    }
    pub(super) struct Parent(OwnedHandle);
    impl Parent {
        pub(super) fn open() -> Option<Self> {
            let current = (-1isize) as *mut c_void;
            let mut info: BasicInfo = unsafe { std::mem::zeroed() };
            let status = unsafe {
                NtQueryInformationProcess(
                    current,
                    0,
                    (&mut info as *mut BasicInfo).cast(),
                    size_of::<BasicInfo>() as u32,
                    std::ptr::null_mut(),
                )
            };
            let pid = u32::try_from(info.parent).ok().filter(|p| *p > 1)?;
            if status != 0 {
                return None;
            }
            let raw = unsafe { OpenProcess(0x0010_0000 | 0x1000, 0, pid) };
            if raw.is_null() {
                return None;
            }
            let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
            let mut parent = 0u64;
            let mut child = 0u64;
            let (mut exited, mut kernel, mut user) = (0, 0, 0);
            if unsafe {
                GetProcessTimes(
                    handle.as_raw_handle(),
                    &mut parent,
                    &mut exited,
                    &mut kernel,
                    &mut user,
                )
            } == 0
                || unsafe {
                    GetProcessTimes(current, &mut child, &mut exited, &mut kernel, &mut user)
                } == 0
                || parent == 0
                || child == 0
                || parent > child
            {
                return None;
            }
            let result = Self(handle);
            result.alive().then_some(result)
        }
        pub(super) fn alive(&self) -> bool {
            unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == 258 }
        }
    }
}

struct Session {
    owner: Arc<OrdinaryControlCompanion>,
    target: OrdinaryControlTarget,
    peer: OrdinaryControlPeer,
}
impl musebench_public_web::NativeControlSession for Session {
    fn port(&self) -> u16 {
        self.target.port()
    }
    fn token(&self) -> &str {
        self.target.token()
    }
    fn confirm(&self, local_port: u16) -> bool {
        self.peer.check_socket(local_port)
            && self
                .owner
                .read_target()
                .is_ok_and(|current| self.target.same_connection(&current))
            && self.peer.check_socket(local_port)
    }
}
pub(crate) fn run(path: &Path) -> std::io::Result<()> {
    let parent = parent_lifetime::Parent::open().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Native app control parent is unavailable.",
        )
    })?;
    let owner = Arc::new(OrdinaryControlCompanion::open(path).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Native app control is unavailable.",
        )
    })?);
    musebench_public_web::run_native_control_stdio_with_lifetime(
        move || {
            let target = owner.read_target().ok()?;
            let peer = target.peer().ok()?;
            Some(Session {
                owner: owner.clone(),
                target,
                peer,
            })
        },
        move || parent.alive(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_platform::{
        ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
        ordinary_profile::{
            OrdinaryControlRead, OrdinaryControlRelay, OrdinaryControlRequest,
            OrdinaryControlScope, OrdinaryProfile,
        },
    };
    use serde_json::json;
    use std::process::Command;
    #[::core::prelude::v1::test]
    fn companion_fixture_child() {
        let Some(path) = std::env::var_os("MUSEBENCH_TEST_CONTROL_CHILD") else {
            return;
        };
        run(Path::new(&path)).unwrap();
    }
    #[::core::prelude::v1::test]
    fn native_companion_original_sdk_real_pipes_and_revocation() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let root = Path::new(
            root.to_str()
                .unwrap()
                .strip_prefix(r"\\?\")
                .unwrap_or(root.to_str().unwrap()),
        )
        .to_path_buf();
        let base = root.join("artifacts").join("native-control-sdk-test");
        std::fs::create_dir_all(&base).unwrap();
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).unwrap();
        let name = nonce.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let path = base.join(name);
        let args = vec![
            "--ordinary-code".to_owned(),
            "--new-native-data-dir".to_owned(),
            path.to_str().unwrap().to_owned(),
        ];
        let capability = "0".repeat(64);
        let claim = UnverifiedOwnerClaim {
            generation: Some("test"),
            capability: Some(&capability),
        };
        let intent = OrdinaryLaunchIntent::parse(&args, claim).unwrap();
        let profile =
            Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
        let profile_path = profile.app_control_profile_path().unwrap();
        let invoke = |mode: &str| {
            let out = Command::new("node")
                .current_dir(&root)
                .arg("test/fixtures/native-control-sdk-pipes.mjs")
                .arg(std::env::current_exe().unwrap())
                .arg(&profile_path)
                .args([mode, "test-wrapper"])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
        };
        let relay = OrdinaryControlRelay::enable_scoped(
            profile.clone(),
            OrdinaryControlScope::WindowCapture,
            Arc::new(|request, _| match request {
                OrdinaryControlRequest::Screenshot => {
                    Some(json!({"type":"image","mimeType":"image/jpeg","data":"/9j/2Q=="}))
                }
                OrdinaryControlRequest::Read(
                    OrdinaryControlRead::AppStatus
                    | OrdinaryControlRead::InspectUi
                    | OrdinaryControlRead::Diagnostics,
                ) => Some(json!({"fixture":"synthetic"})),
                _ => None,
            }),
        )
        .unwrap();
        assert_eq!(invoke("capture")["capture"], "image");
        drop(relay);
        let relay = OrdinaryControlRelay::enable(
            profile.clone(),
            Arc::new(|_| Some(json!({"fixture":"synthetic"}))),
        )
        .unwrap();
        assert_eq!(invoke("deny")["capture"], "denied");
        drop(relay);
        assert_eq!(invoke("revoked")["revoked"], true);
        assert_parent_exit_with_inherited_stdin(&root, &profile_path);
    }

    fn assert_parent_exit_with_inherited_stdin(root: &Path, profile: &Path) {
        use std::{
            ffi::c_void,
            io::{BufRead, BufReader},
            os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::Stdio,
        };
        #[repr(C)]
        struct Basic {
            reserved: *mut c_void,
            peb: *mut c_void,
            extra: [*mut c_void; 2],
            pid: usize,
            parent: usize,
        }
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtQueryInformationProcess(
                p: *mut c_void,
                c: u32,
                i: *mut c_void,
                n: u32,
                r: *mut u32,
            ) -> i32;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenProcess(a: u32, i: i32, p: u32) -> *mut c_void;
            fn WaitForSingleObject(h: *mut c_void, t: u32) -> u32;
            fn TerminateProcess(h: *mut c_void, c: u32) -> i32;
            fn GetExitCodeProcess(h: *mut c_void, c: *mut u32) -> i32;
            fn QueryFullProcessImageNameW(h: *mut c_void, f: u32, b: *mut u16, n: *mut u32) -> i32;
        }
        struct Guard(OwnedHandle);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe {
                    if WaitForSingleObject(self.0.as_raw_handle(), 0) == 258 {
                        TerminateProcess(self.0.as_raw_handle(), 1);
                        WaitForSingleObject(self.0.as_raw_handle(), 2000);
                    }
                }
            }
        }
        let exe = std::env::current_exe().unwrap();
        let mut parent = Command::new("node")
            .current_dir(root)
            .arg("test/fixtures/native-control-parent-exit-test.mjs")
            .arg(&exe)
            .arg(profile)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let held_input = parent.stdin.take().unwrap();
        let parent_id = parent.id();
        let mut line = String::new();
        BufReader::new(parent.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let pid: u32 = line
            .trim()
            .strip_prefix("fixture-child:")
            .unwrap()
            .parse()
            .unwrap();
        let raw = unsafe { OpenProcess(0x0010_0000 | 0x1000 | 1, 0, pid) };
        assert!(!raw.is_null());
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut info: Basic = unsafe { std::mem::zeroed() };
        assert_eq!(
            unsafe {
                NtQueryInformationProcess(
                    handle.as_raw_handle(),
                    0,
                    (&mut info as *mut Basic).cast(),
                    std::mem::size_of::<Basic>() as u32,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        assert_eq!(info.parent, parent_id as usize);
        let mut name = vec![0u16; 32768];
        let mut len = name.len() as u32;
        assert_ne!(
            unsafe {
                QueryFullProcessImageNameW(handle.as_raw_handle(), 0, name.as_mut_ptr(), &mut len)
            },
            0
        );
        let child_path = String::from_utf16(&name[..len as usize]).unwrap();
        assert_eq!(
            std::fs::canonicalize(child_path).unwrap(),
            std::fs::canonicalize(exe).unwrap()
        );
        let child = Guard(handle);
        assert_eq!(
            unsafe { WaitForSingleObject(child.0.as_raw_handle(), 0) },
            258
        );
        assert!(parent.wait().unwrap().success());
        // parent.stdin remains open: only the retained parent handle can wake this child.
        let status = unsafe { WaitForSingleObject(child.0.as_raw_handle(), 3000) };
        let mut code = 1u32;
        let exited = unsafe { GetExitCodeProcess(child.0.as_raw_handle(), &mut code) };
        drop(child);
        drop(held_input);
        assert_eq!(status, 0, "companion did not exit after its parent");
        assert_ne!(exited, 0);
        assert_eq!(code, 0);
    }
}
