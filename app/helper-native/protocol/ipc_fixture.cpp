// Test-only peer: reverse payload. No CUDA computation.
#include "frame.hpp"
#include <algorithm>
#include <filesystem>
#include <fstream>
#include <iostream>
namespace fs = std::filesystem;

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        const fs::path dir(argv[1]);
        const auto request = dir / "1.request";
        const auto size = fs::file_size(request);
        if (size < sync_helper::header_size || size > sync_helper::header_size + 64) return 2;
        sync_helper::bytes data(static_cast<std::size_t>(size));
        std::ifstream in(request, std::ios::binary);
        if (!in.read(reinterpret_cast<char*>(data.data()), static_cast<std::streamsize>(size))) return 2;
        const auto input = sync_helper::decode(data, 64);
        if (input.generation != 7 || input.task_id != 1) return 2;
        auto result = input;
        std::reverse(result.payload.begin(), result.payload.end());
        const auto output = sync_helper::encode(result, 64);
        const auto temp = dir / "1.result.cpp.tmp";
        const auto target = dir / "1.result";
        // A single trusted fixture writer in a fresh private directory.
        if (fs::exists(temp) || fs::exists(target)) return 2;
        std::ofstream out(temp, std::ios::binary);
        out.write(reinterpret_cast<const char*>(output.data()), static_cast<std::streamsize>(output.size()));
        out.close();
        if (!out) return 2;
        fs::create_hard_link(temp, target);
        fs::remove(temp);
    } catch (const std::exception& e) {
        std::cerr << e.what() << '\n';
        return 2;
    }
}
