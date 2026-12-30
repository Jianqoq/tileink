
// A pool draw retains its inverse light probability and two independent
// shape coordinates. Selection never depends on a previous frame.
void build_pool(uint2 p){
    if(p.y>=256u)return;
    uint id=p.y*256u+p.x;
    uint seed=mix_h(id^mix_h(FRAME_NO+settings.options.x));
    float inv;
    uint key=ti_static_draw(light_distribution,LAMPS.x,uniform_h(seed),inv,LAMPS.y);
    float2 uv=float2(uniform_h(seed+1u),uniform_h(seed+2u));
    dst[p]=float4(float(key),uv,inv);
    if(LAMPS.w!=0u&&TI_RAW(42u).w==0u&&
       uint(TI_LOAD(emitters,ti_emitter_at(key,0u)).w)==6u){
        // H9, H63, D41. Importance proposals for a panorama depend on their
        // two shape coordinates and the current environment, not the receiver.
        // Keep the original recentering used by ti_light_ray's sky branch.
        float2 square=(uv-.5)+.5;
        float3 dir,rgb;
        float pdf;
        ti_sky_sample(square,dir,rgb,pdf);
        dst[p+uint2(0,256u)]=float4(dir,pdf);
        dst[p+uint2(0,512u)]=float4(rgb,0);
    }
}
