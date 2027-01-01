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
#if TI_ORDERED_MATH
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
#elif TI_RAW_SINGLE_DISPATCH && TI_STANDARD && TI_NO_MAPS
#if TI_COMPACT_PATH_MATERIALS
    // The compact frame table retains only the factors used by this path.
    uint first=TI_RAW(5).z+5u*row;
    float4 factors=asfloat(TI_RAW(first+1u));
    float4 optical=asfloat(TI_RAW(first+4u));
    values[0]=asfloat(TI_RAW(first));
    values[1]=float4(factors.xy,optical.w,factors.z);
    values[2]=asfloat(TI_RAW(first+2u));
    values[3]=float4(0,0,factors.w,0);
    values[4]=asfloat(TI_RAW(first+3u));
    values[5]=0;
    values[6]=0;
    values[7]=0;
    values[8]=float4(0,0,optical.xy);
    values[9]=0;
    values[10]=0;
    values[11]=float4(optical.z,0,0,0);
#else
    uint first=TI_RAW(5).z+12u*row;
    [unroll]for(uint j=0;j<12;j++)values[j]=asfloat(TI_RAW(first+j));
#endif
#else
    [unroll]for(uint j=0;j<12;j++)values[j]=read_image(0,int2(j,row));
#endif
#if TI_ATLAS_DIELECTRIC
    const bool sg=false;
#else
    bool sg=(uint(values[1].w)&8)!=0;
#endif
#if TI_NO_MAPS || TI_BASE_MAP_ONLY || TI_POINT_COLOR
    // A conditional base lookup inside the 20-slot loop can leave a
    // dynamically indexed 320-byte array in DXIL even with [unroll].
    // Only the general material path needs per-slot samples.
#if TI_NO_MAPS
    float4 base_sample=1;
#elif TI_POINT_COLOR
    uint w,h;
    path_maps[0].GetDimensions(w,h);
    int2 q=clamp(int2(floor(v.uv01.xy*float2(w,h))),0,int2(w,h)-1);
    float4 base_sample=path_maps[0].Load(int3(q,0));
    base_sample.rgb=decode_srgb(base_sample.rgb);
    if(read_image(0,int2(32,row)).z>0)values[2].xyz*=base_sample.rgb;
#elif TI_LINEAR_REPEAT
    float4 base_sample=ti_base_level(row,v.uv01.xy);
#else
    float4 base_sample=mapped(0,0,0,v,row,0,true);
#endif
    float4 mr_sample=1;
#else
    float4 tex[20];
#if TI_CORE_MAPS
    // Absent descriptors return the neutral multiplier. The palette
    // proof includes both faces and rejects custom material graphs.
    [unroll]for(int j=0;j<20;j++)tex[j]=1;
    // Share a single filter body. Keep the results statically indexed
    // so the material array can still be scalarized.
#if TI_CORE_REPEAT && defined(TI_PATH_IMAGES)
    uint present=asuint(READ(0,int2(116,row)).x);
    [loop]while(present!=0u){
        int k=firstbitlow(present);
        present&=present-1u;
#else
    [loop]for(int k=0;k<4;++k){
#endif
        int j=k==3?4:k;
        float4 value=mapped(0,0,0,v,row,j,j==0 || j==4 || (j==1 && sg));
        if(k==0)tex[0]=value;
        else if(k==1)tex[1]=value;
        else if(k==2)tex[2]=value;
        else tex[4]=value;
    }
#else
#ifdef CORE_ONLY
    [unroll]for(int j=0;j<3;j++){
#else
    [loop]for(int j=0;j<20;j++){
#endif
        bool color=j==0||(j==1&&sg)||j==4||j==6||j==10||j==19;
        tex[j]=mapped(0,0,0,v,row,j,color);
    }
#endif
    float4 base_sample=tex[0],mr_sample=tex[1];
#endif
    float3 n=TI_ATTR(0).xyz;
    float4 t=TI_ATTR(1);
#if TI_NO_MAPS || TI_BASE_MAP_ONLY || TI_POINT_COLOR
    // No normal descriptors exist. Preserve the interpolated normal on
    // both layers and still evaluate vertex colors and the material graph.
    values[13]=float4(n,1);
#else
#ifndef CORE_ONLY
    values[13]=float4(read_image(0,int2(52,row)).z>0?perturb_normal(n,t,tex[9].xyz,values[5].z):n,1);
#endif
    if(read_image(0,int2(24,row)).z>0)n=perturb_normal(n,t,tex[2].xyz,values[3].x);
#endif
    float4 base=values[0]*TI_ATTR(2)*base_sample;
#if TI_ATLAS_DIELECTRIC
    float metal=0;
#else
    float metal=sg?0:values[1].x*mr_sample.b;
#endif
    float rough=sg?1-(1-values[1].y)*mr_sample.a:values[1].y*mr_sample.g;
    // Reconstruct the metallic mixture after filtering both color inputs.
    // Missing textures use one, so a constant specular color is sufficient.
    if(sg){
#ifdef CORE_ONLY
        float3 factor=read_image(0,int2(4,row)).rgb;
#else
        float3 factor=values[4].rgb;
#endif
        float3 f0=saturate(factor*mr_sample.rgb);
        float3 diffuse=saturate(base.rgb);
        const float3 weights=float3(0.299f,0.587f,0.114f);
        float specEnergy=sqrt(dot(f0*f0,weights));
        float scale=(1-max(f0.r,max(f0.g,f0.b)))/0.96f;
        float b=sqrt(dot(diffuse*diffuse,weights))*scale+specEnergy-0.08f;
        float disc=max(0.0f,b*b+0.16f*(specEnergy-0.04f));
        metal=specEnergy<0.04f?0:saturate((sqrt(disc)-b)*12.5f);
        float dielectric=1-metal;
        float3 fromDiffuse=diffuse*(scale/max(dielectric,1e-6f));
        float3 fromSpecular=f0-0.04f*dielectric/max(metal,1e-6f);
        base.rgb=saturate(lerp(fromDiffuse,fromSpecular,metal*metal));
#ifndef CORE_ONLY
        // Specular color has already been consumed by the conversion.
        values[4].rgb=1;
#endif
    }
    EvaluatedGraph g=eval_graph(0,v,row,base,metal,rough,sg,pos.xyz,n);
    values[0]=g.base;
    values[1].xy=float2(g.metal,g.rough);
#ifndef CORE_ONLY
#if TI_NO_MAPS || TI_BASE_MAP_ONLY || TI_POINT_COLOR
    // Identity samples leave all multipliers intact. Retain the original
    // interpolation order for the upper thickness bound.
    values[3].y=1;
    values[7].w=lerp(values[7].z,values[7].w,1.0f);
#else
    values[2].xyz*=tex[4].xyz;
    values[3].y=lerp(1,tex[3].x,values[3].y);
    values[4]*=float4(sg?float3(1,1,1):tex[6].rgb,tex[5].a);
    values[5]*=float4(tex[7].r,tex[8].g,1,tex[17].r);
    values[6]*=float4(tex[10].rgb,tex[11].a);
    values[7].x*=tex[13].r;
    values[7].w=lerp(values[7].z,values[7].w,tex[14].g);
    values[8].x*=tex[12].b;
    if(read_image(0,int2(64,row)).z>0)values[8].y+=atan2(tex[12].g*2-1,tex[12].r*2-1);
    values[8].zw*=float2(tex[15].r,tex[16].g);
    values[10]*=float4(tex[19].rgb,tex[18].a);
#endif
#endif
    values[12]=float4(n,1);
    values[14]=float4(row,slot,TI_ATTR(0).w,1);
    values[15]=t;
#undef TI_ATTR
}
