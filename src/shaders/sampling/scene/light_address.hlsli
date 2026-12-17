// Linear heap addressing allows a partial last page without shader variants.
uint2 ti_node_at(uint node,uint plane){return uint2(node%2048u,(node/2048u)*3u+plane);}
uint2 ti_emitter_at(uint key,uint plane){return uint2(key%1024u,(key/1024u)*5u+plane);}

// The same world cell maps to the same slot until it leaves the level.
int3 ti_origin(float3 eye,float pitch,uint3 dims){return int3(floor(eye/pitch))-int3(dims/2u);}
int3 ti_wrap_cell(int3 cell,uint3 dims){
    int3 d=int3(dims);
    return (cell%d+d)%d;
}
