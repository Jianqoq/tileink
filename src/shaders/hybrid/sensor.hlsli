// Recover containing volumes once per camera (Cycles, Li, D92).
// The list follows the same object and absolute IOR convention as ti_interior.
// Store only the matching object IDs. The palette is stable for this frame.
#define HY_SENSOR_BASE (HY_IR_BASE+HY_REUSE_SLOTS*HY_IR_STRIDE)
#if HY_GBUFFER
TiMedia hy_sensor_volumes() {
    TiMedia active=ti_media(1),pending=ti_media(1);
    // Avoid a direction parallel to an axis or a grid diagonal. Its
    // orientation does not affect membership in nested closed shells.
    float3 d=normalize(float3(1,sqrt(2.0f),sqrt(3.0f)));
    float t=0;
    [loop]for(uint i=0u;i<128u;i++){
        TiHit hit;
        if(!ti_trace_from(HY_CAMERA,d,t,HY_INF,255u,~0u,~0u,hit,0,false,true))return active;
        t=asfloat(asuint(max(0.f,hit.t))+1u);
        uint row=objects.Load(88u+80u*hit.obj);
        if(row>=TI_ROWS(0).y || read_image(0,int2(8,row)).w<=0 ||
           (uint(read_image(0,int2(1,row)).w)&16u)!=0u)continue;
        float3 a,e,f;
        ti_triangle_edges(hit.obj,hit.prim,a,e,f);
        bool entry=dot(cross(e,f),d)<0;
        float eta=max(1.f,read_image(0,int2(3,row)).z);
        TiInterface edge=ti_boundary(pending,hit.obj,entry,eta,true);
        if(entry || edge.op==2u){
            if(!ti_cross(pending,edge,hit.obj))break;
        }else{
            // An unmatched outward crossing belongs to the initial set.
            edge=ti_boundary(active,hit.obj,true,eta,true);
            if(!ti_cross(active,edge,hit.obj))break;
        }
    }
    // A partial set may have the wrong enclosing IOR. Use local inference.
    return ti_media(1);
}
void hy_store_sensor_volumes(){
    TiMedia m=hy_sensor_volumes();
    next_queue.Store(HY_SENSOR_BASE,m.depth);
    [loop]for(uint i=0u;i<m.depth;i++)
        next_queue.Store(HY_SENSOR_BASE+4u*(m.depth-i),m.ids[i]);
}
#else
TiMedia hy_camera_volumes(){
    TiMedia m=ti_media(1);
    m.depth=next_queue.Load(HY_SENSOR_BASE);
#if HY_COMPACT_MEDIA
    [unroll]for(uint i=0u;i<8u;i++){
        if(i<m.depth)m.ids[i]=next_queue.Load(HY_SENSOR_BASE+4u*(m.depth-i));
    }
    if(m.depth>0u)m.current_ior=ti_compact_ior(m.ids[0]);
#else
    [loop]for(uint i=0u;i<m.depth;i++){
        uint obj=next_queue.Load(HY_SENSOR_BASE+4u*(i+1u));
        m.ids[i]=obj;
        uint row=objects.Load(88u+80u*obj);
        m.indices[i]=max(1.f,read_image(0,int2(3,row)).z);
    }
#endif
    return m;
}
#endif
