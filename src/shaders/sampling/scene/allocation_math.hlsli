// Odd film widths leave the last pixel unpaired. Linear pixel indices
// divided by two would alias different winners on every other row.
uint ti_tail_slot(uint2 p,uint width){return p.y*(width/2u)+p.x/2u;}

// Minimize variance under a work constraint. Segment count is a pilot
// estimate, not a timer. Shrink single-path observations toward the prior.
float ti_priority(float deviation,float segments,float confidence){
    return deviation*rsqrt(lerp(3.0f,max(1.0f,segments),confidence));
}

// Solve variance / retained <= target^2 BEFORE drawing this frame. h.y is
// the population variance of log2(1 + Y) frame means. Correct for small
// histories and avoid a feedback loop when the previous budget shrank.
uint ti_stop(uint paths,float4 h,float3 pilot,float target){
    if(!(target>0) || h.z<3 || paths<3 || !all(isfinite(h)) || !all(isfinite(pilot)))return paths;
    float inv=rcp(h.z-1);
    float variance=h.y*max(h.w,float(paths))*(1+inv)*(1+2*inv);
    // The previous pilot is part of the mean. Use it as a veto, never as
    // another independent observation or to drop a current bright draw.
    float delta=log2(1+max(0,ti_luma(pilot)))-h.x;
    float bound=max(variance,delta*delta);
    float tolerance=target*target;
    if(!(bound<tolerance*float(paths)))return paths;
    return max((paths+1u)/2u,uint(ceil(bound/tolerance)));
}

// A short dark run in front of a concentrated sky is weak evidence.
// Preserve narrow reflection and transmission paths, and limit the
// weight of a first rare hit to 4/3 during the first eight frames.
uint ti_highlight_floor(uint n,float4 h,float roughness,float transmission){
    if(h.x<=0 || roughness<0.3f || transmission>0)return n;
    return h.z<8 ? n-n/4u : 0u;
}
