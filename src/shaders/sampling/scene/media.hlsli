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
    uint op; // 0 thin, 1 enter, 2 exit, 3 camera inside, 4 invalid nesting
};
TiInterface ti_boundary(TiMedia m,uint object_id,bool front,float ior,bool volume){
    TiInterface t;
    t.from_ior=ti_current_ior(m);
    t.to_ior=ior;
    t.op=0u;
    if(volume){
        if(front){
            t.op=m.depth<8u?1u:4u;
            [loop]for(uint j=0;j<m.depth;j++)if(m.ids[j]==object_id)t.op=4u;
        }else if(m.depth==0u){
            t.op=3u;
            t.from_ior=ior;
            t.to_ior=m.exterior;
        }else{
            t.op=m.ids[m.depth-1u]==object_id?2u:4u;
            t.to_ior=m.depth>1u?m.indices[max(m.depth,2u)-2u]:m.exterior;
        }
    }
    return t;
}
bool ti_cross(inout TiMedia m,TiInterface t,uint object_id){
    if(t.op==4u)return false;
    if(t.op==2u)m.depth--;
    if(t.op==1u){
        m.ids[m.depth]=object_id;
        m.indices[m.depth]=t.to_ior;
        m.depth++;
    }
    return true;
}
