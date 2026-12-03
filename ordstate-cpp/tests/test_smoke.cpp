#include <cassert>
#include <cstdint>
#include <cstring>
#include <utility>

#include "ordstate.hpp"

int main() {
    assert(ordstate::abi_version_major() == 0u);
    assert(ordstate::abi_version_minor() == 2u);
    assert(ordstate::abi_capabilities() == 0u);

    ordstate_config_t cfg{};
    cfg.struct_size = static_cast<uint32_t>(sizeof(cfg));
    cfg.max_orders = 4;
    cfg.max_aliases = 16;
    cfg.max_aliases_per_order = 4;
    cfg.max_ledger_entries = 16;
    cfg.max_execs_per_order = 8;
    cfg.max_seen_reports = 16;
    cfg.hash_seed[0] = 0x55;

    ordstate::VenueHandle venue;
    assert(ordstate::VenueHandle::create(cfg, venue) == ORDSTATE_STATUS_OK);
    assert(static_cast<bool>(venue));
    ordstate::VenueHandle moved_venue = std::move(venue);
    assert(!static_cast<bool>(venue));
    assert(static_cast<bool>(moved_venue));

    ordstate::ClientHandle client;
    assert(ordstate::ClientHandle::create(cfg, client) == ORDSTATE_STATUS_OK);
    assert(static_cast<bool>(client));
    ordstate::ClientHandle moved_client = std::move(client);
    assert(!static_cast<bool>(client));
    assert(static_cast<bool>(moved_client));

    uint8_t digest[32]{};
    assert(ordstate_venue_config_digest(moved_venue.get(), &digest, nullptr) == ORDSTATE_STATUS_OK);
    assert(ordstate_client_config_digest(moved_client.get(), &digest, nullptr) ==
           ORDSTATE_STATUS_OK);
    return 0;
}
