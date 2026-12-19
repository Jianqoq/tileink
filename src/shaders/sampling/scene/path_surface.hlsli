// x is the current world diameter, y the angular rate of growth.
float2 ti_camera_cone(float3 position){
    uint4 config=TI_RAW(6u);
    float pixel=asfloat(config.x);
    return config.y!=0u ? float2(pixel*length(position-asfloat(TI_RAW(2u)).xyz),pixel):float2(pixel,0);
}
float2 ti_advance_cone(float2 cone,float distance,float spread,float refraction){
    cone.y=min(2.0f,cone.y*refraction+spread);
    return float2(cone.x+distance*cone.y,cone.y);
}
// Explicit missing-row failure. Never read an unrelated screen-space texel
// when the ray goes off screen or crosses a second object.
bool ti_path_material(TiHit hit,float3 view,float diameter,TiFootprint footprint,out float3 dn[2],out float4 m[16],out float4 uv){
    dn[0]=dn[1]=0;
    [unroll]for(uint i=0;i<16;i++)m[i]=0;
    uv=0;
    uint row=objects.Load(88+80*hit.obj);
    if(row>=TI_ROWS(0).y)return false;
    float4 attr[9];
    ti_attributes(float4(float(hit.obj),float(hit.prim),hit.uv),hit.normal,0,view,diameter,footprint,dn,attr);
    uv=attr[3];
    ti_evaluate(0,hit.obj,row,float4(hit.position,1),attr,m);
#if TI_STANDARD
    // Expose the palette invariants to the optimizer before both the
    // connection and continuation use the same lobe and response code.
    m[5].x=0;
    m[6].rgb=0;
    m[7].x=0;
    m[8].x=0;
#if TI_NO_TRANSMISSION || TI_NO_GLASS
    m[8].z=0;
#endif
#if !TI_BASE_MAP_ONLY
    m[10].w=0;
#endif
#endif
    return true;
}
