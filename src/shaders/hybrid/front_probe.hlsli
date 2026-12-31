float3 hy_probe_direction(uint2 p,HySurface m,float3 eye,float2 u,bool joint) {
    return joint?normalize(hy_joint_direction(p,m,eye,u)):hy_cone(m.n,sqrt(1-u.y),u.x);
}
bool hy_probe_below_surface(HySurface m,float3 d,bool joint) {
    return dot(d,m.g)<=0 || (joint && dot(m.n,d)<=0);
}

#if HY_GROUPED_FRONT
bool hy_front_task(uint index,out uint item,out bool joint) {
    uint2 counts=hy_front_queue.Load2(0u);
    joint=index>=counts.x;
    item=0u;
    if(index>=counts.x+counts.y)return false;
    uint at=joint?HY_SIZE.x*HY_SIZE.y-1u-(index-counts.x):index;
    item=hy_front_queue.Load(16u+4u*at);
    return true;
}
#endif

#if HY_PROBE_FIRST || HY_PROBE_FIRST_REPLAY
// First-hit wavefront handoff after Laine, Karras and Aila (2013).
// Full precision per queue index, in the tail after both task spans.
uint hy_front_hit_address(uint index) {
    return 16u+4u*HY_SIZE.x*HY_SIZE.y+HY_FRONT_HIT_BYTES*index;
}
#endif

#if HY_PROBE_FIRST
void hy_probe_first(uint2 launch) {
    uint index=hy_task_index(launch),item;
    bool joint;
    if(!hy_front_task(index,item,joint))return;
    uint2 p=hy_coord(item&HY_PIXEL_MASK);
    HySurface m=hy_load(gbuf,p);
    if(!any(hy_diffuse(m)>0))return;

    float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    uint2 id=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
    uint seed=hy_seed(p,0x8ca02747u);
    float2 u=hy_draw(seed);
    float3 d=hy_probe_direction(p,m,normalize(HY_CAMERA-pos),u,joint);
    TiHit hit=(TiHit)0;
    float distance=-1;
    if(!hy_probe_below_surface(m,d,joint))
        distance=hy_closest(pos,d,id,m.g,hit)?hit.t:HY_INF;
    uint address=hy_front_hit_address(index);
    hy_front_queue.Store4(address,asuint(float4(d,distance)));
    hy_front_queue.Store4(address+16u,uint4(hit.obj,hit.prim,asuint(hit.uv)));
}
#endif
