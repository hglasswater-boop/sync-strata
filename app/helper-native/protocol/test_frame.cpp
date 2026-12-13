#include "frame.hpp"
#include <cassert>
#include <stdexcept>

using namespace sync_helper;

int main() {
    const bytes fixture{'S','H','P','1',7,0,0,0,0,0,0,0,1,0,0,0,0,0,0,0,3,0,0,0,'a','b','c'};
    const frame input{7,1,{'a','b','c'}};
    assert(encode(input,3) == fixture);
    const auto decoded = decode(fixture,3);
    assert(decoded.generation == 7 && decoded.task_id == 1 && decoded.payload == input.payload);
    auto rejects = [](const bytes& b, std::size_t limit) {
        try { (void)decode(b,limit); return false; }
        catch (const std::invalid_argument&) { return true; }
    };
    auto bad = fixture;
    bad.resize(23); assert(rejects(bad,3));
    assert(rejects(fixture,2));
    bad = fixture; bad.pop_back(); assert(rejects(bad,3));
    bad = fixture; bad[4] = 0; assert(rejects(bad,3));
    bad = fixture; bad[0] = 0; assert(rejects(bad,3));
    bad = fixture; bad.push_back(0); assert(rejects(bad,4));
    try { (void)encode(frame{1,0,{}},0); assert(false); }
    catch (const std::invalid_argument&) {}
}
