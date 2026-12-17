// Nested closed volumes are identified by the live instance, never by
// material ID (two nested shells may share a material). No mutation at TIR.
struct TiMedia {
    uint ids[8];
    float indices[8];
    uint depth;
    float exterior;
};
TiMedia ti_media(float exterior){
    TiMedia m=(TiMedia)0;
    m.exterior=exterior;
    return m;
}
float ti_current_ior(TiMedia m){
    return m.depth>0u?m.indices[max(1u,m.depth)-1u]:m.exterior;
}
struct TiInterface {
    float from_ior,to_ior;
    uint op; // 0 thin, 1 enter, 2 exit, 3 inferred interior, 4 invalid
    uint slot;
};
TiInterface ti_boundary(TiMedia m,uint object_id,bool front,float ior,bool volume){
    TiInterface t;
    t.from_ior=ti_current_ior(m);
    t.to_ior=ior;
    t.op=0u;
    t.slot=0u;
    if(volume){
        if(front){
            t.op=m.depth<8u?1u:4u;
            [loop]for(uint j=0;j<m.depth;j++)if(m.ids[j]==object_id)t.op=4u;
        }else if(m.depth==0u){
            t.op=3u;
            t.from_ior=ior;
            t.to_ior=m.exterior;
        }else{
            // Last entered wins. Leaving a buried volume changes the
            // membership, but there is no optical boundary at that point.
            t.op=4u;
            [loop]for(uint j=0;j<m.depth;j++)if(m.ids[j]==object_id){
                t.slot=j;
                t.op=2u;
                t.to_ior=j+1u<m.depth?t.from_ior:(j>0?m.indices[max(j,1u)-1u]:m.exterior);
            }
        }
    }
    return t;
}
bool ti_cross(inout TiMedia m,TiInterface t,uint object_id){
    if(t.op==4u)return false;
    if(t.op==2u){
        m.depth--;
        [loop]for(uint i=t.slot;i<m.depth;i++){
            m.ids[i]=m.ids[i+1u];
            m.indices[i]=m.indices[i+1u];
        }
    }
    if(t.op==1u){
        m.ids[m.depth]=object_id;
        m.indices[m.depth]=t.to_ior;
        m.depth++;
    }
    return true;
}
#if TI_PREFIX==4
// A point on a rounded crease can land across both adjacent faces.
// Start a solid continuation on the chosen geometric side. Scale the
// displacement by the projected coordinate uncertainty, not the distance
// to the camera. Thin sheets and ordinary visibility rays keep exact ends.
float3 ti_depart(TiHit hit,bool through,bool solid){
    if(!solid)return hit.position;
    float3 n=through?-hit.normal:hit.normal;
    float error=dot(abs(n),abs(hit.position))*2.38418579e-7f;
    precise float3 start=hit.position+n*error;
    return start;
}
// Trace backward from the first hit. An odd number of crossings of a
// closed shell puts the incident ray inside it. Reverse the recovered
// list so the nearest entry takes priority. No per-instance CPU state.
bool ti_interior(inout TiMedia m,float3 position,float3 view,uint2 face){
    TiHit h;
    TiMedia pending=ti_media(m.exterior);
    [loop]for(uint k=0;k<128u;k++){
        if(!ti_closest_from(position,view,0,3.402823466e38f,255u,face,h)){
            [loop]for(uint j=0;j<m.depth/2u;j++){
                uint b=m.depth-1u-j;
                uint id=m.ids[j];float eta=m.indices[j];
                m.ids[j]=m.ids[b];m.indices[j]=m.indices[b];
                m.ids[b]=id;m.indices[b]=eta;
            }
            return true;
        }
        position=h.position;
        face=uint2(h.obj,h.prim);
        uint row=objects.Load(88+80*h.obj);
        if(row>=TI_ROWS(0).y||read_image(0,int2(8,row)).w<=0)continue;
        float3 a,e,f;
        ti_triangle_edges(h.obj,h.prim,a,e,f);
        float eta=max(1.0f,read_image(0,int2(3,row)).z);
        bool entering=dot(cross(e,f),view)<0;
        TiInterface t=ti_boundary(pending,h.obj,entering,eta,true);
        // An unmatched reverse exit encloses the camera. An unmatched
        // reverse entry (an open back plane) cannot establish membership.
        if(entering||t.op==2u){
            if(!ti_cross(pending,t,h.obj))return false;
        }else{
            TiInterface initial=ti_boundary(m,h.obj,true,eta,true);
            if(!ti_cross(m,initial,h.obj))return false;
        }
    }
    return false;
}
#endif
