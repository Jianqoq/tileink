// Canonical source sample = packed light ID (one based), unit-square
// coordinates and generalized inverse selection weight. Replaying this
// representation at another receiver needs no change of area measure.
#if TI_REUSE_STAGE != 2
uint ti_light_select(float3 position,float3 n,float2 u,out float weight){
    uint key;
#if TI_LIGHT_GRID
    uint4 dims=asuint(settings.gates);
    uint levels=dims.w>>16u;
    dims.w&=65535u;
    int3 cell=0;
    uint layer=0;
    for(;layer<max(1u,levels);layer++){
        float pitch=settings.rules.w*float(1u<<layer);
        float3 coord=levels==0u?floor((position-settings.rules.xyz)/pitch):
            floor(position/pitch)-float3(ti_origin(settings.rules.xyz,pitch,dims.xyz));
        if(all(coord>=0.0f) && all(coord<float3(dims.xyz))){
            cell=int3(coord);
            if(levels!=0u)cell=ti_wrap_cell(cell+ti_origin(settings.rules.xyz,pitch,dims.xyz),dims.xyz);
            break;
        }
    }
    if(layer<max(1u,levels)){
        uint slot=min(uint(u.x*float(dims.w)),dims.w-1u);
        uint2 texel=uint2(uint(cell.x)*dims.w+slot,uint(cell.y)+dims.y*(uint(cell.z)+layer*dims.z));
        float4 entry=TI_LOAD(light_cells,texel);
        key=uint(entry.x)-1u;
        weight=entry.y;
    }else
#endif
    {
        key=ti_light_bvh(position,n,u,weight);
    }

    return key;
}

float4 ti_propose(uint2 p,float3 position,float3 n,uint index){
    float weight;
    uint key=ti_light_select(position,n,ti_light_random(p,settings.layout_info.x,index),weight);
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
    float2 uv=kind>=3u ? ti_light_random(p,settings.layout_info.y,index):float2(0.5f,0.5f);
    return float4(float(key+1u),uv,weight);
}
#endif

TiEmitterRay ti_replay(float4 sample_data,float3 position){
    uint key=uint(sample_data.x)-1u;
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
    return ti_light_ray(key,kind,position,sample_data.yz-0.5f);
}
