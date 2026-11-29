// One uint4 per invocation. Each block, word address and sweep has a distinct pattern.
RWStructuredBuffer<uint4> data : register(u0);
RWStructuredBuffer<uint> firstBadWord : register(u1);
cbuffer PatternParams : register(b0) { uint block; uint epoch; uint initialize; uint padding; }
uint4 pattern(uint index, uint round) {
    uint x = (index ^ (block * 0x9e3779b9u)) * 0x85ebca6bu;
    x ^= x >> 16;
    x += (round >> 1) * 0x27d4eb2du;
    uint4 v = uint4(x, ~x, x ^ (index * 0xc2b2ae35u), (x << 13) | (x >> 19));
    return (round & 1u) ? ~v : v;
}
groupshared uint bad;
[numthreads(256,1,1)]
void exercise(uint3 id : SV_DispatchThreadID, uint lane : SV_GroupIndex) {
    if (initialize != 0) { data[id.x] = pattern(id.x,0); return; }
    if (lane == 0) bad = 0xffffffffu;
    GroupMemoryBarrierWithGroupSync();
    uint4 actual = data[id.x];
    uint4 expected = pattern(id.x,epoch);
    if (any(actual != expected)) {
        uint channel = actual.x != expected.x ? 0 : actual.y != expected.y ? 1 : actual.z != expected.z ? 2 : 3;
        InterlockedMin(bad,id.x*4+channel);
    }
    data[id.x] = pattern(id.x,epoch+1);
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0 && bad != 0xffffffffu) InterlockedMin(firstBadWord[0],bad);
}
