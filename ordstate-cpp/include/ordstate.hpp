#ifndef ORDSTATE_HPP
#define ORDSTATE_HPP

#include <cstdint>
#include <utility>

#include "ordstate.h"

namespace ordstate {

/// Returns the C ABI major version reported by the linked library.
[[nodiscard]] inline uint32_t abi_version_major() noexcept {
    return ::ordstate_abi_version_major();
}

/// Returns the C ABI minor version reported by the linked library.
[[nodiscard]] inline uint32_t abi_version_minor() noexcept {
    return ::ordstate_abi_version_minor();
}

/// Returns the C ABI capability bitmask reported by the linked library.
[[nodiscard]] inline uint64_t abi_capabilities() noexcept {
    return ::ordstate_abi_capabilities();
}

/// Move-only RAII wrapper over `ordstate_venue_t*`. Contains no business logic.
class VenueHandle final {
public:
    VenueHandle() noexcept = default;
    explicit VenueHandle(::ordstate_venue_t *ptr) noexcept : ptr_(ptr) {}

    ~VenueHandle() noexcept { reset(); }

    VenueHandle(const VenueHandle &) = delete;
    VenueHandle &operator=(const VenueHandle &) = delete;

    VenueHandle(VenueHandle &&other) noexcept : ptr_(std::exchange(other.ptr_, nullptr)) {}
    VenueHandle &operator=(VenueHandle &&other) noexcept {
        if (this != &other) {
            reset();
            ptr_ = std::exchange(other.ptr_, nullptr);
        }
        return *this;
    }

    /// Creates a new `VenueHandle` from `config`.
    [[nodiscard]] static ::ordstate_status_t create(
        const ::ordstate_config_t &config,
        VenueHandle &out,
        ::ordstate_diag_t *diag = nullptr) noexcept {
        ::ordstate_venue_t *raw = nullptr;
        const auto status = ::ordstate_venue_create(&config, &raw, diag);
        if (status == ORDSTATE_STATUS_OK) {
            out.reset(raw);
        }
        return status;
    }

    void reset(::ordstate_venue_t *ptr = nullptr) noexcept {
        if (ptr_ != nullptr) {
            ::ordstate_venue_free(ptr_);
        }
        ptr_ = ptr;
    }

    [[nodiscard]] ::ordstate_venue_t *get() noexcept { return ptr_; }
    [[nodiscard]] const ::ordstate_venue_t *get() const noexcept { return ptr_; }
    [[nodiscard]] explicit operator bool() const noexcept { return ptr_ != nullptr; }

private:
    ::ordstate_venue_t *ptr_{nullptr};
};

/// Move-only RAII wrapper over `ordstate_client_t*`. Contains no business logic.
class ClientHandle final {
public:
    ClientHandle() noexcept = default;
    explicit ClientHandle(::ordstate_client_t *ptr) noexcept : ptr_(ptr) {}

    ~ClientHandle() noexcept { reset(); }

    ClientHandle(const ClientHandle &) = delete;
    ClientHandle &operator=(const ClientHandle &) = delete;

    ClientHandle(ClientHandle &&other) noexcept : ptr_(std::exchange(other.ptr_, nullptr)) {}
    ClientHandle &operator=(ClientHandle &&other) noexcept {
        if (this != &other) {
            reset();
            ptr_ = std::exchange(other.ptr_, nullptr);
        }
        return *this;
    }

    /// Creates a new `ClientHandle` from `config`.
    [[nodiscard]] static ::ordstate_status_t create(
        const ::ordstate_config_t &config,
        ClientHandle &out,
        ::ordstate_diag_t *diag = nullptr) noexcept {
        ::ordstate_client_t *raw = nullptr;
        const auto status = ::ordstate_client_create(&config, &raw, diag);
        if (status == ORDSTATE_STATUS_OK) {
            out.reset(raw);
        }
        return status;
    }

    void reset(::ordstate_client_t *ptr = nullptr) noexcept {
        if (ptr_ != nullptr) {
            ::ordstate_client_free(ptr_);
        }
        ptr_ = ptr;
    }

    [[nodiscard]] ::ordstate_client_t *get() noexcept { return ptr_; }
    [[nodiscard]] const ::ordstate_client_t *get() const noexcept { return ptr_; }
    [[nodiscard]] explicit operator bool() const noexcept { return ptr_ != nullptr; }

private:
    ::ordstate_client_t *ptr_{nullptr};
};

}  // namespace ordstate

#endif  // ORDSTATE_HPP
