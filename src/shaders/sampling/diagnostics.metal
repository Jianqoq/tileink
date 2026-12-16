kernel void sample_grid(constant TiParams &settings [[buffer(0)]],
#if TI_ALLOCATED
    texture2d<float,access::read> allocation [[texture(3)]],
#endif
#if TI_ALGORITHMS & 4
    texture2d<float,access::read> ti_mask [[texture(1)]],
#endif
    texture2d<float,access::write> destination [[texture(2)]],
    uint2 p [[thread_position_in_grid]]) {
    if(all(p<settings.region.xy)){
        TiParams c=settings;
#if TI_ALLOCATED
        c.address.w=uint(allocation.read(p).x);
#endif
        destination.write(ti_measure(p,c TI_STBN_USE),p);
    }
}
