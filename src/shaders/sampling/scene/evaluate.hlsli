#ifndef TI_PATH_SURFACE
float4 attribute_at(uint2 p,uint i){
    return read_attr(geo,p,i,settings.region.xy);
}
#endif
float3 perturb_normal(float3 n,float4 t,float3 tex,float scale){
    float3 dir=(2*tex-1)*float3(scale,scale,1);
    return unit_or(n*dir.z+t.xyz*dir.x+cross(n,t.xyz)*(dir.y*t.w),n);
}
#if TI_LINEAR_REPEAT
// One resident page, UV0 and level zero for both minification and magnification.
// Decode each neighbor before interpolation, including across atlas rows.
float4 ti_base_texel(uint2 addr){
    float4 c=path_maps[0].Load(int3(addr,0));
#if TI_LINEAR_PAGE
    return c;
#else
    return float4(decode_srgb(c.rgb),c.a);
#endif
}
float4 ti_base_level(uint row,float2 uv){
    uint4 rect=uint4(read_image(0,int2(16,row)));
    if(rect.z==0u)return 1;
    float2 pos=uv*float2(rect.zw);
    int2 q=int2(floor(pos-0.5f));
    // Wrap the first tap exactly for arbitrary image sizes. Its neighbor
    // is either the next texel or the first texel across the seam.
    uint2 a=uint2(wrap_coord(q.x,int(rect.z),1u),wrap_coord(q.y,int(rect.w),1u));
    uint2 b=(a+1u)*uint2(a+1u<rect.zw);
    uint4 at=rect.x+uint4(a.x,b.x,a.x,b.x)+uint4(a.y,a.y,b.y,b.y)*rect.z;
    uint w,h;
    path_maps[0].GetDimensions(w,h);
    uint4 x=at&(w-1u),y=(at>>firstbitlow(w))+rect.y;
    float2 t=pos-0.5f-float2(q);
    float4 c0=ti_base_texel(uint2(x.x,y.x));
    float4 c1=ti_base_texel(uint2(x.y,y.y));
    float4 c2=ti_base_texel(uint2(x.z,y.z));
    float4 c3=ti_base_texel(uint2(x.w,y.w));
#if TI_LOCAL_RAYGEN
    return ti_rg_lerp(ti_rg_lerp(c0,c1,t.x),ti_rg_lerp(c2,c3,t.x),t.y);
#else
    return lerp(lerp(c0,c1,t.x),lerp(c2,c3,t.x),t.y);
#endif
}
#endif
void ti_evaluate(uint2 p,uint slot,uint row,float4 pos,
#ifdef TI_PATH_SURFACE
                 float4 attributes[9],
#define TI_ATTR(i) attributes[i]
#else
#define TI_ATTR(i) attribute_at(p,i)
#endif
                 inout float4 values[16]){
    Varying v;
    v.uv01=TI_ATTR(3);v.uv23=TI_ATTR(4);
    v.dx01=TI_ATTR(5);v.dx23=TI_ATTR(6);
    v.dy01=TI_ATTR(7);v.dy23=TI_ATTR(8);
    #ifdef CORE_ONLY
    [unroll]for(uint j=0;j<4;j++)values[j]=read_image(0,int2(j,row));
#else
    [unroll]for(uint j=0;j<12;j++)values[j]=read_image(0,int2(j,row));
#endif
    float4 tex[20];
    bool sg=(uint(values[1].w)&8)!=0;
    #ifdef CORE_ONLY
    [unroll]for(int j=0;j<3;j++){
#else
#if TI_NO_MAPS || TI_BASE_MAP_ONLY
    [unroll]
#else
    [loop]
#endif
    for(int j=0;j<20;j++){
#endif
#if TI_NO_MAPS
        // The atlas has no referenced images. Keep graph evaluation,
        // vertex colors and all constant factors, with identity texels.
        tex[j]=1;
#elif TI_LINEAR_REPEAT
        tex[j]=j==0?ti_base_level(row,v.uv01.xy):1;
#elif TI_BASE_MAP_ONLY
        // Only the base map is bound. Keep all scalar lobes, including
        // diffuse transmission, and sample the same mip and footprint.
        tex[j]=j==0?mapped(0,0,0,v,row,0,true):1;
#else
        bool color=j==0||(j==1&&sg)||j==4||j==6||j==10||j==19;
        tex[j]=mapped(0,0,0,v,row,j,color);
#endif
    }
    float3 n=TI_ATTR(0).xyz;
    float4 t=TI_ATTR(1);
#if TI_NO_MAPS || TI_BASE_MAP_ONLY
    // No normal descriptors exist. Preserve the interpolated normal on
    // both layers and still evaluate vertex colors and the material graph.
    values[13]=float4(n,1);
#else
#ifndef CORE_ONLY
    values[13]=float4(read_image(0,int2(52,row)).z>0?perturb_normal(n,t,tex[9].xyz,values[5].z):n,1);
#endif
    if(read_image(0,int2(24,row)).z>0)n=perturb_normal(n,t,tex[2].xyz,values[3].x);
#endif
    float4 base=values[0]*TI_ATTR(2)*tex[0];
    float metal=sg?0:values[1].x*tex[1].b;
    float rough=sg?1-(1-values[1].y)*tex[1].a:values[1].y*tex[1].g;
    EvaluatedGraph g=eval_graph(0,v,row,base,metal,rough,sg,pos.xyz,n);
    values[0]=g.base;
    values[1].xy=float2(g.metal,g.rough);
#ifndef CORE_ONLY
    values[2].xyz*=tex[4].xyz;
    values[3].y=lerp(1,tex[3].x,values[3].y);
    values[4]*=float4(sg?tex[1].rgb:tex[6].rgb,tex[5].a);
    values[5]*=float4(tex[7].r,tex[8].g,1,tex[17].r);
    values[6]*=float4(tex[10].rgb,tex[11].a);
    values[7].x*=tex[13].r;
    values[7].w=lerp(values[7].z,values[7].w,tex[14].g);
    values[8].x*=tex[12].b;
#if !TI_NO_MAPS && !TI_BASE_MAP_ONLY
    if(read_image(0,int2(64,row)).z>0)values[8].y+=atan2(tex[12].g*2-1,tex[12].r*2-1);
#endif
    values[8].zw*=float2(tex[15].r,tex[16].g);
    values[10]*=float4(tex[19].rgb,tex[18].a);
#endif
    values[12]=float4(n,1);
    values[14]=float4(row,slot,TI_ATTR(0).w,1);
    values[15]=t;
#undef TI_ATTR
}
