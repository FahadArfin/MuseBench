//! Local interface enumeration only. Never probe another host or bind to
//! a wildcard. A lost address or replacement interface ends the listener.
use super::MobileDevicesError;
use std::net::{IpAddr, Ipv4Addr, TcpStream};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub(super) address: Ipv4Addr,
    adapter: u32,
    mask: u32,
}

const LOCAL: Endpoint = Endpoint {
    address: Ipv4Addr::LOCALHOST,
    adapter: 0,
    mask: 0,
};

fn private(address: Ipv4Addr) -> bool {
    // Private LANs and shared address space used by private VPN adapters.
    let [a, b, _, _] = address.octets();
    address.is_private() || a == 100 && (64..=127).contains(&b)
}

fn adapters() -> Vec<Endpoint> {
    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetIpAddrTable(table: *mut u32, size: *mut u32, ordered: i32) -> u32;
    }
    // MIB_IPADDRTABLE consists of a DWORD count followed by MIB_IPADDRROW
    // (five DWORDs and two USHORTs). Address and mask are in network order.
    let mut words = vec![0u32; 1 + 6 * 4096];
    let mut size = (words.len() * 4) as u32;
    let mut result = vec![LOCAL];
    // SAFETY: both pointers refer to writable, aligned storage owned by this
    // thread for the entire synchronous call. `size` is the buffer capacity
    // in bytes; the API does not retain either pointer. A nonzero result is
    // rejected before any returned table data is inspected.
    if unsafe { GetIpAddrTable(words.as_mut_ptr(), &mut size, 0) } != 0 {
        return result;
    }
    let count = words[0] as usize;
    if count > 4096 || (1 + count * 6) * 4 > size as usize { return result; }
    for row in words[1..].chunks_exact(6).take(count) {
        let address = Ipv4Addr::from(row[0].to_ne_bytes());
        let mask = u32::from_be(row[2]);
        let flags = row[5] >> 16;
        if !private(address) || row[1] == 0 || flags & (0x08 | 0x40) != 0
            || mask == 0 || mask.leading_ones() != mask.count_ones()
        {
            continue;
        }
        result.push(Endpoint { address, adapter: row[1], mask });
    }
    result
}

pub(super) fn choices() -> Vec<Ipv4Addr> {
    let all = adapters();
    let mut unique = std::collections::BTreeMap::<Ipv4Addr, usize>::new();
    for route in all { *unique.entry(route.address).or_default() += 1; }
    std::iter::once(LOCAL.address).chain(unique.into_iter()
        .filter_map(|(address, count)| (address != LOCAL.address && count == 1).then_some(address))
        .take(64)).collect()
}

impl Endpoint {
    pub(super) fn resolve(address: Ipv4Addr) -> Result<Self, MobileDevicesError> {
        if address == LOCAL.address { return Ok(LOCAL); }
        let mut found = adapters().into_iter().filter(|a| a.address == address);
        let selected = found.next().ok_or(MobileDevicesError::Unavailable)?;
        if found.next().is_some() { return Err(MobileDevicesError::Conflict); }
        Ok(selected)
    }

    pub(super) fn current(self) -> bool { Self::resolve(self.address) == Ok(self) }

    pub(super) fn accepts(self, io: &TcpStream) -> bool {
        if io.local_addr().ok().map(|a| a.ip()) != Some(IpAddr::V4(self.address)) {
            return false;
        }
        let Some(IpAddr::V4(peer)) = io.peer_addr().ok().map(|a| a.ip()) else { return false; };
        if self == LOCAL { return peer.is_loopback(); }
        private(peer) && self.current()
    }
}
