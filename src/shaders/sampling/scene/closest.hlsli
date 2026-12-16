if(any(p>=settings.region.xy))return;
    uint2 step_y=uint2(0,settings.region.y);
    // Read directions first. Inactive lanes share one cache line rather
    // than fetching the entire origin plane on sparse ray grids.
    float4 b=TI_LOAD(rays,p+step_y);
    bool active=all(isfinite(b))&&dot(b.xyz,b.xyz)>0.0f&&b.w>0.0f;
    float4 a=TI_LOAD(rays,active?p:uint2(0,0));
    TiHit hit=(TiHit)0;
    float status=-1.0f;
    if(active&&all(isfinite(a))&&a.w>=0.0f&&b.w>a.w){
        if((settings.region.w&1u)!=0u){
            uint2 none=uint2(0xffffffffu,0xffffffffu);
            float tr=ti_transmittance(a.xyz,b.xyz,a.w,b.w,none,none,settings.region.z);
            TI_STORE(p,float4(tr,tr,tr,1));
            TI_STORE(p+step_y,float4(0,0,0,0));
            TI_STORE(p+2u*step_y,float4(0,0,0,0));
            return;
        }
        status=ti_closest(a.xyz,b.xyz,a.w,b.w,settings.region.z,hit)?1.0f:0.0f;
    }
    TI_STORE(p,status>0.0f?float4(hit.obj+1u,hit.prim+1u,hit.t,1):float4(0,0,0,status));
    TI_STORE(p+step_y,float4(hit.normal,0));
    TI_STORE(p+2u*step_y,float4(hit.uv,0,0));
}
