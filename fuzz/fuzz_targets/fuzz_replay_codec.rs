#![no_main]

use libfuzzer_sys::fuzz_target;
use ordstate_core::prelude::*;

fuzz_target!(|data: &[u8]| {
    let mut venue = VenueRegistry::try_new(RegistryConfig::for_orders(8, [0xC3; 16])).expect("v");
    let mut client = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xC3; 16])).expect("c");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    // Feed arbitrary untrusted bytes to both replay decoders — must never panic or corrupt state.
    let _ = venue.replay_record(data, &mut vbuf);
    venue.check_invariants().expect("venue replay invariants");

    let _ = client.replay_record(data, &mut cbuf);
    client.check_invariants().expect("client replay invariants");
});
