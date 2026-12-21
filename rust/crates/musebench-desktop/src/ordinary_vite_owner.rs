//! Only the process retained from the original suspended launch may own
//! the reviewed IPv4 endpoint. A PID reopened later is not proof of identity.
use musebench_platform::process::ViteProcess;
use std::{ffi::c_void, mem::size_of, ptr};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;

// The desktop's Windows features do not include IP Helper. Use only its
// listener-only, owning-PID table. No sockets are opened or probed.
#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn GetExtendedTcpTable(
        table: *mut c_void,
        size: *mut u32,
        order: i32,
        family: u32,
        class: i32,
        reserved: u32,
    ) -> u32;
}

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const TCP_TABLE_OWNER_PID_LISTENER: i32 = 3;
const MIB_TCP_STATE_LISTEN: u32 = 2;
const MAX_TABLE_BYTES: u32 = 4 * 1024 * 1024;

fn check_listeners(pid: u32, port: u16, family: u32) -> bool {
    // Both MIB_TCPTABLE_OWNER_PID and MIB_TCP6TABLE_OWNER_PID start with
    // one DWORD count. Their rows contain only DWORDs and 16-byte arrays.
    // Offsets below are in DWORDs, matching the native four-byte alignment.
    let (stride, local_port, state) = match family {
        AF_INET => (6, 2, 0),
        AF_INET6 => (14, 5, 12),
        _ => return false,
    };
    let query = |table, size: &mut u32| unsafe {
        GetExtendedTcpTable(table, size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
    };
    let mut bytes = 0;
    if query(ptr::null_mut(), &mut bytes) != ERROR_INSUFFICIENT_BUFFER.0
        || !(4..=MAX_TABLE_BYTES).contains(&bytes)
        || bytes % 4 != 0
    {
        return false;
    }
    let mut buffer = vec![0u32; bytes as usize / size_of::<u32>()];
    // A growing table, truncated read or an unsupported family is inconclusive.
    if query(buffer.as_mut_ptr().cast(), &mut bytes) != 0 || bytes % 4 != 0 {
        return false;
    }
    let Some((&count, data)) = buffer
        .get(..bytes as usize / size_of::<u32>())
        .and_then(|table| table.split_first())
    else {
        return false;
    };
    if count as usize > data.len() / stride {
        return false;
    }
    let mut found = false;
    for row in data.chunks_exact(stride).take(count as usize) {
        if row[state] != MIB_TCP_STATE_LISTEN {
            return false;
        }
        // Only the low 16 bits hold the port, in network byte order.
        if u16::from_be(row[local_port] as u16) != port {
            continue;
        }
        // Reject any other binding of this port, even by the same process.
        // An IPv6 wildcard may also serve IPv4 via a dual-stack socket.
        if family != AF_INET
            || found
            || row[1].to_ne_bytes() != [127, 0, 0, 1]
            || row[5] != pid
        {
            return false;
        }
        found = true;
    }
    found == (family == AF_INET)
}

pub(crate) fn owns_loopback(owner: &ViteProcess, port: u16) -> bool {
    let Some(pid) = owner.running_pid() else { return false };
    port != 0 && pid != std::process::id()
        && check_listeners(pid, port, AF_INET6)
        && check_listeners(pid, port, AF_INET)
        && owner.running_pid() == Some(pid)
}
