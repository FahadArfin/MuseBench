#[test]
fn native_control_companion_tracks_owned_loopback_and_revocation() {
    use crate::ordinary_profile::{OrdinaryControlCompanion, OrdinaryControlRelay};
    use std::{
        net::{Ipv4Addr, TcpStream},
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let path = fixture.root.join("control-companion");
    let profile = Arc::new(fixture.create("control-companion").unwrap());
    let relay = OrdinaryControlRelay::enable(
        profile,
        Arc::new(|_| Some(serde_json::json!({"fixture":"synthetic"}))),
    )
    .unwrap();
    let reader = OrdinaryControlCompanion::open(&path).unwrap();
    let target = reader.read_target().unwrap();
    assert_eq!(target.pid(), std::process::id());
    assert!(!format!("{target:?}").contains(target.token()));
    let peer = target.peer().unwrap();
    let socket = TcpStream::connect((Ipv4Addr::LOCALHOST, target.port())).unwrap();
    let local = socket.local_addr().unwrap().port();
    let until = Instant::now() + Duration::from_secs(1);
    while !peer.check_socket(local) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(peer.check_socket(local));
    assert!(target.same_connection(&reader.read_target().unwrap()));
    drop(socket);
    relay.revoke();
    drop(relay);
    assert!(reader.read_target().is_err());
}
