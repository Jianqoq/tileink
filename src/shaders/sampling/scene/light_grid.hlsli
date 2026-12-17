// Each texel is one independent RIS reservoir. Draw uniformly from the
// packed live leaves, then resample by a cell-wide irradiance estimate.
// This is the world-space candidate stage, with no history or integration.
if(any(p>=settings.region.xy))return;
uint count=settings.region.z;
float4 result=0;
if(count>0u){
    uint4 dims=asuint(settings.gates);
    bool follow=(dims.w>>16u)!=0u;
    dims.w&=65535u;
    uint layer=p.y/(dims.y*dims.z);
    uint3 cell=uint3(p.x/dims.w,p.y%dims.y,(p.y/dims.y)%dims.z);
    float cell_size=settings.rules.w*float(1u<<layer);
    float3 center=settings.rules.xyz+(float3(cell)+0.5f)*cell_size;
    if(follow){
        int3 low=ti_origin(settings.rules.xyz,cell_size,dims.xyz);
        int3 absolute=low+ti_wrap_cell(int3(cell)-low,dims.xyz);
        uint period=settings.features.w;
        if(period>0u){
            int3 old=ti_origin(asfloat(settings.features.xyz),cell_size,dims.xyz);
            bool kept=all(absolute>=old)&&all(absolute<old+int3(dims.xyz));
            if(kept && (p.x%dims.w)%period!=settings.region.w%period)return;
        }
        center=(float3(absolute)+0.5f)*cell_size;
    }
    float radius=max(1e-6f,cell_size*0.8660254f);
    TiReservoir reservoir=ti_empty();
    TiAddress addr=ti_address(settings.options.x,p,settings.region.w,settings.options.w,settings.layout_info.x,0u,0u,0u);
    uint draws=settings.options.y;
    for(uint i=0u;i<draws;i++){
        float2 u=ti_draw(addr,i,false).xy;
        uint leaf=settings.options.z+min(uint(u.x*float(count)),count-1u);
        uint id=uint(TI_LOAD(light_tree,ti_node_at(leaf,2)).x)-1u;
        float4 lower=TI_LOAD(light_tree,ti_node_at(leaf,0));
        float4 upper=TI_LOAD(light_tree,ti_node_at(leaf,1));
        float score=upper.w;
        if(lower.w>0.0f){
            float3 delta=TI_LOAD(emitters,ti_emitter_at(id,1)).xyz-center;
            float square=dot(delta,delta)+radius*radius;
            score=lower.w/(12.56637061f*square);
            uint kind=uint(TI_LOAD(emitters,ti_emitter_at(id,0)).w);
            if(kind>=2u && kind<=4u){
                float3 axis=TI_LOAD(emitters,ti_emitter_at(id,2)).xyz;
                if(kind>=3u){
                    float3 area=cross(axis,TI_LOAD(emitters,ti_emitter_at(id,3)).xyz);
                    axis=area*rsqrt(max(dot(area,area),1e-30f));
                }
                float facing=(radius-dot(axis,delta))*rsqrt(square);
                if(kind==2u){
                    float outer=TI_LOAD(emitters,ti_emitter_at(id,2)).w;
                    facing=(facing-outer)/(1.0f-outer);
                }
                score*=max(0.01f,saturate(facing));
            }
        }
        score=clamp(score,1e-12f,1e18f);
        reservoir=ti_add(reservoir,id,score,score,1u,u.y);
    }
    // The input proposal has mass 1/count. Carry the generalized
    // inverse weight sum(target / proposal) / (M * selected target).
    result=float4(float(reservoir.handle+1u),float(count)*ti_normalization(reservoir),0,0);
}
TI_STORE(p,result);
}
