#pragma once
#include <cstddef>
#include <cstdint>
#include <stdexcept>
#include <vector>

namespace sync_helper {

using bytes = std::vector<std::uint8_t>;
inline constexpr std::size_t header_size = 24;
inline constexpr std::size_t max_payload = 64u * 1024u * 1024u;

struct frame {
    std::uint64_t generation;
    std::uint64_t task_id;
    bytes payload;
};

inline void append_le(bytes& out, std::uint64_t value, unsigned width) {
    for (unsigned i = 0; i < width; ++i)
        out.push_back(static_cast<std::uint8_t>(value >> (8 * i)));
}

inline std::uint64_t read_le(const bytes& in, std::size_t offset, unsigned width) {
    std::uint64_t value = 0;
    for (unsigned i = 0; i < width; ++i)
        value |= std::uint64_t(in[offset + i]) << (8 * i);
    return value;
}

inline bytes encode(const frame& f, std::size_t limit) {
    if (limit > max_payload || !f.generation || !f.task_id || f.payload.size() > limit)
        throw std::invalid_argument("invalid helper frame");
    bytes out{'S', 'H', 'P', '1'};
    out.reserve(header_size + f.payload.size());
    append_le(out, f.generation, 8);
    append_le(out, f.task_id, 8);
    append_le(out, f.payload.size(), 4);
    out.insert(out.end(), f.payload.begin(), f.payload.end());
    return out;
}

inline frame decode(const bytes& in, std::size_t limit) {
    if (limit > max_payload || in.size() < header_size ||
        in[0] != 'S' || in[1] != 'H' || in[2] != 'P' || in[3] != '1')
        throw std::invalid_argument("invalid helper header");
    const auto generation = read_le(in, 4, 8);
    const auto task_id = read_le(in, 12, 8);
    const auto length = read_le(in, 20, 4);
    if (!generation || !task_id || length > limit || length != in.size() - header_size)
        throw std::invalid_argument("invalid helper frame");
    return {generation, task_id, bytes(in.begin() + header_size, in.end())};
}

} // namespace sync_helper
