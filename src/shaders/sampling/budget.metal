#define TI_TARGET target_map.read(uint2(0,0)).x
#define TI_SYNC threadgroup_barrier(mem_flags::mem_threadgroup)
#define TI_OBS(q) observations.read(uint2(q))
#define TI_PREV(q) previous.read(uint2(q))
#define TI_MOTION flow.read(p)
#define TI_OUT(x) destination.write(x,p)
kernel void allocate_samples(constant TiBudget& settings [[buffer(0)]],
    texture2d<float,access::read> observations [[texture(1)]],
    texture2d<float,access::write> destination [[texture(2)]],
#if TI_HISTORY
    texture2d<float,access::read> previous [[texture(3)]],
#endif
#if TI_FIELD
    texture2d<float,access::read> flow [[texture(4)]],
#endif
#if TI_CONTROL
    texture2d<float,access::read> target_map [[texture(5)]],
#endif
    uint2 p [[thread_position_in_grid]],uint lane [[thread_index_in_threadgroup]]){
    threadgroup float2 tree[128];
    threadgroup uint counts[128];
