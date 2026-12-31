if(any(p>=settings.region.xy))return;
uint key=p.y*1024u+p.x;
if(key>=settings.region.z)return;
if(key<settings.region.w){
    for(uint row=0u;row<5u;row++){
        uint2 at=ti_emitter_at(key,row);
        TI_STORE(at,TI_LOAD(emitters,at));
    }
    return;
}
#if TI_SKY_QUADS
if(key+settings.options.w>=settings.region.z){
    uint cell=key+settings.options.w-settings.region.z;
    float4 c=TI_LOAD(sky_cells,uint2(cell,0));
    float4 rect=TI_LOAD(sky_cells,uint2(cell,1));
    // Match the tree's scalar importance while retaining linear RGB.
    float scale=rect.z*rect.z*(c.w/max(1e-30f,ti_luma(c.xyz)));
    TI_STORE(ti_emitter_at(key,0),float4(c.xyz,6));
    TI_STORE(ti_emitter_at(key,1),rect);
    TI_STORE(ti_emitter_at(key,2),float4(0,0,0,0));
    TI_STORE(ti_emitter_at(key,3),float4(0,0,0,scale));
    TI_STORE(ti_emitter_at(key,4),TI_LOAD(sky_cells,uint2(cell,2)));
    return;
}
#else
if(settings.options.y!=0u && key+1u==settings.region.z){
    // The directional MIS proposal can omit the diffuse background.
    // Light selection always uses the full solid-angle integral.
    float mean=clamp(TI_FLOAT(settings.options.z),1e-12f,1e18f);
    TI_STORE(ti_emitter_at(key,0),float4(mean,mean,mean,6));
    TI_STORE(ti_emitter_at(key,1),float4(0,0,0,0));
    TI_STORE(ti_emitter_at(key,2),float4(0,0,0,0));
    TI_STORE(ti_emitter_at(key,3),float4(0,0,0,1));
    TI_STORE(ti_emitter_at(key,4),float4(float(settings.options.y),0,0,0));
    return;
}
#endif
uint lo=0u,hi=settings.options.x;
while(lo+1u<hi){
    uint mid=(lo+hi)/2u;
    if(TI_RAW(2u*mid).x<=key)lo=mid;
    else hi=mid;
}
uint4 range=TI_RAW(2u*lo);
uint4 rgb=TI_RAW(2u*lo+1u);
uint prim=key-range.x;
float3 a,e,f;
ti_triangle_edges(range.z,prim,a,e,f);
TI_STORE(ti_emitter_at(key,0),float4(asfloat(rgb.xyz),4.0f+float(rgb.w)));
TI_STORE(ti_emitter_at(key,1),float4(a+(e+f)/3.0f,0));
TI_STORE(ti_emitter_at(key,2),float4(e,0));
float scale=1;
uint material=0;
#if TI_BUILD_MAPS && defined(TI_PATH_IMAGES)
uint row=objects.Load(88u+80u*range.z);
if(row<TI_ROWS(0).y && read_image(0,int2(32,row)).z>0){
    material=row+1u;
    // Four equal-area subtriangle centroids estimate power only. Even a
    // missed bright texel retains support in the global NEE-AT distribution.
    float3 mean=0.25f*(ti_emissive_map(row,range.z,prim,float2(1,1)/6)
        +ti_emissive_map(row,range.z,prim,float2(4,1)/6)
        +ti_emissive_map(row,range.z,prim,float2(1,4)/6)
        +ti_emissive_map(row,range.z,prim,float2(1,1)/3));
#if TI_REFINE_MESH_POWER
    if(!any(mean>0)){
        // A sparse emission map can miss all four power taps. Use a
        // fixed Hammersley net over the triangle (D39) before assigning
        // it the minimum light-table mass. This only changes selection
        // probabilities; the chosen point still uses actual emission.
        [loop]for(uint draw=0u;draw<64u;++draw){
            float u=(float(draw)+0.5f)/64.0f;
            float v=(float(reversebits(draw)>>26u)+0.5f)/64.0f;
            float r=sqrt(u);
            mean+=ti_emissive_map(row,range.z,prim,r*float2(1-v,v));
        }
        mean/=64.0f;
    }
#endif
    float3 emission=asfloat(rgb.xyz);
    scale=ti_luma(emission*mean)/max(1e-20f,ti_luma(emission));
}
#endif
TI_STORE(ti_emitter_at(key,3),float4(f,scale));
TI_STORE(ti_emitter_at(key,4),float4(float(range.w),float(range.z),float(prim),float(material)));
}
