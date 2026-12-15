// A camera-only frame keeps each surface ID but shares one matrix.
// Clamp the index before the load, including on branch-flattening drivers.
uint PREVIOUS_SLOT(MOTION_TABLE table,uint slot){
    bool shared_pose=SLOT_WORD(table,0u)==0xffffffffu;
    uint mapped=SLOT_WORD(table,shared_pose?min(slot,1u):slot);
    return shared_pose?slot:mapped;
}
// Transform each covered sample back through the same object's previous pose.
// Motion is in pixels, from the current unjittered image to the previous one.
// Compute it at consumption time, avoiding velocity quantization and a write pass.
float decode_depth(float4 z){
    return dot(z.rgb,float3(255.0f,65280.0f,16711680.0f))/16777215.0f;
}
uint object_slot(float4 v) {
    uint3 rgb=uint3(round(v.rgb*255.0f));
    return rgb.x+256*rgb.y+65536*rgb.z;
}
// The pose delta is normalized by the current clip w. After adding
// it, pos.w equals previous_w/current_w and is no longer necessarily one.
float4 previous_clip(float2 here,float2 size,float depth,float2 jitter,float4 delta,
                     MOTION_TABLE table,uint slot){
    float4 pos=float4(here/size*float2(2,-2)+float2(-1,1),depth,1);
    delta.xy-=jitter*float2(2,-2)/size*delta.w;
    pos+=delta;
    if(SLOT_WORD(table,0u)==0xffffffffu)slot=min(slot,1u);
    return COL(table,slot,0)*pos.x+COL(table,slot,1)*pos.y+COL(table,slot,2)*pos.z+COL(table,slot,3)*pos.w;
}
