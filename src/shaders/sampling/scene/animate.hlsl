ByteAddressBuffer config : register(t0);
Texture2D<float4> rows : register(t1);
RWByteAddressBuffer table : register(u2);

[numthreads(8,8,1)]
void animate(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
    uint i = (group.x + 65535 * group.y) * 64 + thread;
    uint4 c = config.Load4(0);
    if (i >= c.x) return;
    uint base = 32 + 80*i;
    // Posed vertices can move even when every affine component is unchanged.
    if (asfloat(table.Load(base-4))<0) {
        uint slot=uint(asfloat(table.Load(base-16)));
        if (config.Load(16+slot*4)!=0) table.Store(base+48,c.w);
    }
    int3 p = int3(i % c.y, i / c.y, 0), step = int3(0,c.z,0);
    float4 a = rows.Load(p), b = rows.Load(p + step), d = rows.Load(p + step*2);
    float det = dot(a.xyz,cross(b.xyz,d.xyz));
    if (!all(isfinite(a)) || !all(isfinite(b)) || !all(isfinite(d)) || !isfinite(det) || det == 0) return;
    if (all(table.Load4(base)==asuint(a)) && all(table.Load4(base+16)==asuint(b))
        && all(table.Load4(base+32)==asuint(d))) return;
    table.Store4(base,asuint(a));
    table.Store4(base+16,asuint(b));
    table.Store4(base+32,asuint(d));
    table.Store(base+48,c.w);
}
