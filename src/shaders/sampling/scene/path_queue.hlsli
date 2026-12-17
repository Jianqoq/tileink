// Two buckets share one allocation, growing in opposite directions.
// Each nonempty bucket starts at a group boundary, even for a partial tile.
void ti_enqueue(uint index,bool boundary){
    uint before;
    next_queue.InterlockedAdd(boundary?4u:0u,1u,before);
    uint offset=boundary?settings.region.x*settings.region.y-1u-before:before;
    next_queue.Store(16+4*offset,index);
    if((before&63u)==0u){
        uint block;
        next_queue.InterlockedAdd(8,1,block);
        launch.InterlockedMax(0,min(4096u,block+1u));
        launch.InterlockedMax(4,1u+block/4096u);
    }
}
bool ti_pop(inout uint2 p,uint lane){
    uint3 info=worklist.Load3(0);
    uint group=p.x/8+(p.y/8)*4096u;
    if(group>=info.z)return false;
    uint ordinary=(info.x+63u)/64u;
    bool boundary=group>=ordinary;
    uint job=(boundary?group-ordinary:group)*64u+lane;
    if(job>=(boundary?info.y:info.x))return false;
    if(boundary)job=settings.region.x*settings.region.y-1u-job;
    uint index=worklist.Load(16+job*4);
    p=uint2(index%settings.region.x,index/settings.region.x);
    return true;
}
#if !TI_WAVEFRONT
void ti_append(uint index,TiHit hit){
    uint row=objects.Load(88+80*hit.obj);
    ti_enqueue(index,row<TI_ROWS(0).y && read_image(0,int2(8,row)).z>0);
}
struct TiPath {
    TiFootprint footprint;
    TiHit hit;
    TiMedia media;
    float3 view;
    float2 cone;
    float log_pdf,survival;
    uint atoms;
};
// A unique pixel owns its state across all permutations. Only the stack
// prefix is initialized/read. No closure, texture or triangle is uploaded.
void ti_save(uint id,TiPath x){
    uint addr=192u*id;
    path_state.Store3(addr+144,asuint(x.footprint.dx));
    path_state.Store3(addr+156,asuint(x.footprint.dy));
    path_state.Store3(addr+168,asuint(x.footprint.vx));
    path_state.Store3(addr+180,asuint(x.footprint.vy));
    path_state.Store4(addr,uint4(asuint(x.hit.position),x.hit.obj));
    path_state.Store4(addr+16,uint4(asuint(x.hit.normal),x.hit.prim));
    path_state.Store4(addr+32,uint4(asuint(x.view),x.media.depth));
    path_state.Store4(addr+48,asuint(float4(x.hit.uv,x.cone)));
    path_state.Store4(addr+64,uint4(asuint(x.log_pdf),asuint(x.survival),x.atoms,asuint(x.hit.t)));
    [loop]for(uint i=0;i<x.media.depth;i++)
        path_state.Store2(addr+80+8*i,uint2(x.media.ids[i],asuint(x.media.indices[i])));
}
TiPath ti_load_path(uint id,uint2 pixel,uint bounce){
    TiPath x=(TiPath)0;
    x.media=ti_media(asfloat(TI_RAW(0).x));
    if(bounce==0){
        uint2 dy=uint2(0,settings.region.y);
        float4 pos=TI_LOAD(receivers,pixel+3u*dy);
        float4 face=TI_LOAD(receivers,pixel+dy);
        float4 normal=TI_LOAD(receivers,pixel);
        x.hit.position=pos.xyz;
        x.hit.normal=normal.xyz;
        x.hit.t=pos.w>0?normal.w:-1;
        x.hit.obj=uint(face.x);x.hit.prim=uint(face.y);x.hit.uv=face.zw;
        float4 camera=asfloat(TI_RAW(2));
        x.view=camera.w==0?-camera.xyz:normalize(camera.xyz-pos.xyz);
        if(dot(x.hit.normal,x.view)<0)x.view=-x.view;
        x.cone=ti_camera_cone(pos.xyz);
        x.footprint=ti_camera_frame(pos.xyz,x.view,x.hit.normal);
        x.survival=1;
        return x;
    }
    uint addr=192u*id;
    x.footprint.dx=asfloat(path_state.Load3(addr+144));
    x.footprint.dy=asfloat(path_state.Load3(addr+156));
    x.footprint.vx=asfloat(path_state.Load3(addr+168));
    x.footprint.vy=asfloat(path_state.Load3(addr+180));
    uint4 pos=path_state.Load4(addr),n=path_state.Load4(addr+16);
    uint4 v=path_state.Load4(addr+32),meta=path_state.Load4(addr+64);
    float4 uv=asfloat(path_state.Load4(addr+48));
    x.hit.position=asfloat(pos.xyz);x.hit.obj=pos.w;
    x.hit.normal=asfloat(n.xyz);x.hit.prim=n.w;
    x.hit.uv=uv.xy;x.cone=uv.zw;
    x.hit.t=asfloat(meta.w);
    x.view=asfloat(v.xyz);x.media.depth=v.w;
    x.log_pdf=asfloat(meta.x);x.survival=asfloat(meta.y);x.atoms=meta.z;
    [loop]for(uint i=0;i<x.media.depth;i++){
        uint2 medium=path_state.Load2(addr+80+8*i);
        x.media.ids[i]=medium.x;x.media.indices[i]=asfloat(medium.y);
    }
    return x;
}
#endif
