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
// Evaluate into the caller's zeroed slots, keeping unused channels zero.
void ti_finish_material(TiHit hit,uint row,float4 attr[9],inout float4 m[16],out float4 uv){
    uv=attr[3];
    ti_evaluate(0,hit.obj,row,float4(hit.position,1),attr,m);
#if TI_POINT_PROGRAM
    ti_program_surface(hit.position,uv.xy,attr[1],row,m);
#endif
#if TI_STANDARD || TI_SIMPLE_LOBES
    // Expose the palette invariants to the optimizer before both the
    // connection and continuation use the same lobe and response code.
    m[5].x=0;
    m[6].rgb=0;
    m[7].x=0;
#if TI_WHITE_SPECULAR || TI_ATLAS_DIELECTRIC
    m[4].rgb=1.0f;
#endif
    m[8].x=0;
#if TI_NO_TRANSMISSION || TI_NO_GLASS
    m[8].z=0;
#endif
#if TI_STANDARD && !TI_BASE_MAP_ONLY && !TI_LINEAR_MAPS && !TI_POINT_LOOKUP
    m[10].w=0;
#endif
#endif
}
// Explicit missing-row failure. Never read an unrelated screen-space texel
// when the ray goes off screen or crosses a second object.
bool ti_path_material(inout TiHit hit,float3 view,float diameter,inout TiFootprint footprint,out float3 dn[2],out float4 m[16],out float4 uv,out float3 departure,bool rebuild=false){
    departure=0;
    dn[0]=dn[1]=0;
    [unroll]for(uint i=0;i<16;i++)m[i]=0;
    uint row=objects.Load(88+80*hit.obj);
#if !(TI_TERMINAL_VISIBILITY && TI_LINEAR_PAGE) && !TI_BOUND_MATERIAL_ROWS
    // QueryCache validates every index. Terminal visibility also proves
    // the bound palette covers the scene, as does the hybrid frame proof.
    if(row>=TI_ROWS(0).y){
        uv=0;
        return false;
    }
#endif
    float4 attr[9];
    ti_attributes(hit,rebuild,view,diameter,footprint,dn,departure,attr);
    ti_finish_material(hit,row,attr,m,uv);
    return true;
}

bool ti_path_material(TiHit hit,float3 view,float diameter,TiFootprint footprint,out float3 dn[2],out float4 m[16],out float4 uv){
    float3 unused;
    return ti_path_material(hit,view,diameter,footprint,dn,m,uv,unused);
}
