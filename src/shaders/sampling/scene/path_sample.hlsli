float2 ti_path_sample_at(uint2 p,uint domain,uint bounce,uint index,uint frame){
#if TI_REFERENCE_WINDOW
    p+=TI_RAW(13).xy;
#endif
    uint4 opt=settings.options;
#if TI_PROGRESSIVE
    // The frame is a separate key, independent of the requested budget.
    opt.y=0u;
#elif TI_STANDALONE && !TI_LOCAL
    // The single-sample net has log2(1) index bits.
    opt.y=0u;
#endif
    TiAddress address=ti_address(opt.x,p,frame,opt.y,domain,bounce,0u,opt.z);
#if (TI_PROGRESSIVE && (TI_LOCAL_SINGLE || TI_FUSED_LOCAL || TI_FILTERED_PATH))
    // At 1 SPP the frame occupies the whole index. Camera already
    // uses Owen-Sobol and the stratified path selects it for every
    // other domain. Keep the per-pixel and per-bounce scramble.
    address.sequence_id=1u;
    return ti_draw(address,0u,false TI_STBN_USE).xy;
#else
#if TI_INTEGRATE
#if TI_FILM_SINGLE
    // Dense, single-branch dispatch. All indices are in the base net.
    const uint branch=0u;
#else
    // A secondary branch shares the exact primary address. Subsequent
    // dimensions are scrambled independently, including BSDF selection.
    uint branch=index>>30u;
    if(branch!=0u){
        index&=0x3fffffffu;
        if(bounce>0u)address.point_key=ti_pcg(address.point_key^(0xd932dc6bu*branch));
    }
    if(index>=settings.features.z){
        address.point_key=ti_pcg(address.point_key^0x1e1b357du);
        index-=settings.features.z;
    }
#endif
#if TI_BLUE_PATH
    // Shift every point of a dyadic net by the same word. Leading bits
    // come from the STBN volume, lower bits retain per-pixel randomness.
    // Keep a separate toroidal translation per domain and per suffix.
    if(bounce<2u){
        uint2 tile=p>>5u;
        uint key=ti_pcg(address.key^(address.time_index>>5u)^(bounce>0u?branch:0u)*0x19a4c117u);
        uint shift=ti_pcg(ti_pcg(key^tile.x)^tile.y);
        uint3 pos=(uint3(p,address.time_index)+uint3(shift,shift>>5u,shift>>10u))&31u;
        uint2 rank=uint2(TI_LOAD(ti_mask,uint2(pos.x,pos.y+32u*pos.z)).xy*255.0f+0.5f);
        uint k=ti_pcg(address.point_key^address.time_index);
        uint n=ti_domain_index(index,k,opt.y);
        uint b=reversebits(n);
        // Anchor the scrambled zero to the blue-noise shift.
        uint2 net=ti_owen(uint3(b,ti_pascal(b),0),k).xy^ti_owen(uint3(0,0,0),k).xy;
        uint2 delta=net^((rank<<24u)|(ti_scrambles(k).xy>>8u));
        return float2(delta>>8u)*(1.0f/16777216.0f);
    }
#endif
#if TI_PROGRESSIVE
    // A fixed prefix of the 2D Sobol net for every sample budget.
    // Scrambling the index from high bits to low maps every aligned
    // 2^m block to another such block. Cancel the image of zero so the
    // first path remains the single-sample path.
    uint key=ti_pcg(address.point_key^address.time_index);
    uint v=TI_REVERSE(ti_scramble(index,key)^ti_scramble(0u,key));
    uint2 xy=uint2(v,ti_pascal(v));
    // Randomize the net within each frame, not just its traversal.
    // Odd multiplication of reversed words preserves every leading-bit
    // partition. The frame's original Sobol point is the digital shift.
    xy=TI_REVERSE(TI_REVERSE(xy)*(ti_scrambles(key).xy|1u));
    uint t=TI_REVERSE(address.time_index);
    xy^=uint2(t,ti_pascal(t));
    return ti_to_unit(ti_owen(uint3(xy,0u),address.point_key)).xy;
#else
    // Preserve the original routes for the single-sample kernel,
    // independent paths and the suffix of a blue-noise block.
    if(settings.features.w!=0u && domain!=TI_RAW(0).w){
        uint k=ti_pcg(address.point_key^frame);
        uint mask=(1u<<opt.y)-1u;
        uint n=(index*(k|1u)+ti_pcg(k))&mask;
        n^=n>>max(1u,opt.y/2u);
        address.sequence_id=1u;
        return ti_draw(address,n,false TI_STBN_USE).xy;
    }
#endif
#endif
#if !TI_PROGRESSIVE
    return ti_draw(address,index,false TI_STBN_USE).xy;
#endif
#endif
}
float2 ti_path_sample(uint2 p,uint domain,uint bounce,uint index){
    return ti_path_sample_at(p,domain,bounce,index,settings.region.w);
}

// Only the four dimension-zero draws at a path vertex share this table.
// Keep the camera, termination and all other sampling routes independent.
float2 ti_vertex_sample(uint2 p,uint domain,uint column,uint bounce,uint index,uint frame){
#if TI_RAW_VERTEX_KEYS
    // Single-sample stratified RayGen has zero index bits and uses the
    // frame number for the Sobol point. Only the frame and domain keys
    // are shared. The PCG and Owen operations still scramble each pixel.
#if TI_REFERENCE_WINDOW
    p+=TI_RAW(13).xy;
#endif
    uint2 frameKeys=TI_RAW(22).xy;
    uint key=TI_RAW(frameKeys.x+bounce)[column];
    uint pointKey=ti_pcg(ti_pcg(key^p.x)^p.y);
    return ti_to_unit(ti_owen(uint3(TI_REVERSE(frame),frameKeys.y,0u),pointKey)).xy;
#elif TI_HIT_QUEUE && TI_PROGRESSIVE && (!TI_MULTI_GUIDES || TI_GUIDE_PAIR)
#if TI_POINT_PROGRAM
    uint offset=34u+TI_POINT_COUNT; // skip host parameters and optional data
#else
    const uint offset=25u;
#endif
    uint key=TI_RAW(offset+1u+bounce)[column];
    uint pointKey=ti_pcg(ti_pcg(key^p.x)^p.y);
    uint v=TI_REVERSE(frame);
    uint2 xy=uint2(v,TI_RAW(offset).x);
#if TI_GUIDE_PAIR
    // The scrambled difference of indices 0 and 1 is one for any key.
    // Its bit reversal and Pascal image are both 0x80000000, so the
    // reversed-word multiplication reduces to the odd multiplier.
    uint2 shift=ti_scrambles(ti_pcg(pointKey^frame)).xy|1u;
    xy^=TI_REVERSE(shift)*index;
#endif
    return ti_to_unit(ti_owen(uint3(xy,0),pointKey)).xy;
#else
    return ti_path_sample_at(p,domain,bounce,index,frame);
#endif
}
