// Odd film widths leave the last pixel unpaired. Linear pixel indices
// divided by two would alias different winners on every other row.
uint ti_tail_slot(uint2 p,uint width){return p.y*(width/2u)+p.x/2u;}

// Minimize variance under a work constraint. Segment count is a pilot
// estimate, not a timer. Shrink single-path observations toward the prior.
float ti_priority(float deviation,float segments,float confidence){
    return deviation*rsqrt(lerp(3.0f,max(1.0f,segments),confidence));
}

// A temporal estimate and an independent check against the previous
// frame's first sample must agree. Never stop based on the current draw.
uint ti_stop(uint paths,float4 h,float3 pilot){
    if(h.z<3 || paths<2)return paths;
    float check=abs(log2(1+max(0,ti_luma(pilot)))-h.x);
    float se=sqrt(max(0,h.y*h.w/float(paths)));
    float confidence=saturate(1-max(check/0.16f,se/0.045f));
    return paths-uint(confidence*float(paths/2u)+0.5f);
}
