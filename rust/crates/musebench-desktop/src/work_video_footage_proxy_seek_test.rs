// A proxy hit never advances Footage. Simulate those hits by leaving the
// decoder untouched, then compare each miss with a fresh sequential reader.
#[::core::prelude::v1::test]
fn proxy_hits_then_forward_and_backward_originals_match_direct_decode() {
    let _runtime = MediaRuntime::start();
    let bytes = long_gop(false);
    let end = Instant::now() + Duration::from_secs(60);
    let mut original = Footage::open(&bytes, &|| true).unwrap();
    original.streamed = true;
    // Proxy hits at 3.0 and 7.0 seconds leave the original decoder at
    // its previous picture. Exercise both forward jumps and backward scrubs.
    for (seconds, proxy_hit) in [
        (0.0, false), (3.0, true), (4.5, false), (7.0, true),
        (7.5, false), (2.0, true), (1.5, false), (0.0, true),
        (0.0, false), (5.0, false), (4.0, false),
    ] {
        if proxy_hit {
            continue;
        }
        // The reference never seeks and never shares decoder state.
        let mut direct = Footage::open(&bytes, &|| true).unwrap();
        let expected = direct.at(seconds, end, &|| true).unwrap().clone();
        let actual = original.at(seconds, end, &|| true).unwrap();
        assert_eq!(actual, &expected, "source time {seconds}");
    }
}
