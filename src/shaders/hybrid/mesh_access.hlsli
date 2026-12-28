// Vertex, index and BVH offsets are bytes. The third logical slot aliases
// bind vertices for rigid meshes. Keep data loads identical to the HW path.
#define HY_SOFTWARE 1
struct HyMeshStream {
    uint base;
    uint Load(uint at){return soft_data.Load(base+at);}
    uint2 Load2(uint at){return soft_data.Load2(base+at);}
    uint3 Load3(uint at){return soft_data.Load3(base+at);}
    uint4 Load4(uint at){return soft_data.Load4(base+at);}
};
HyMeshStream hy_stream(uint slot) {
    HyMeshStream stream;
    stream.base=soft_data.Load(16u*(slot/3u)+4u*(slot%3u));
    return stream;
}
#define TI_MESH(slot) hy_stream(slot)
