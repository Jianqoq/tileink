// Level-zero coverage is shared by raster visibility and ray traversal.
// TI_ALPHA_PAGE selects one bound draw texture or a non-uniform ray table entry.
int ti_wrap(int i,int n,uint mode){
    if(mode==0u)return clamp(i,0,n-1);
    int period=mode==1u?n:2*n;
    int x=i-period*int(floor(float(i)/float(period)));
    return x<n?x:period-1-x;
}
float ti_alpha_texel(uint tex,uint4 rect,uint4 blocks,int2 p,uint mode){
    uint2 uv=uint2(ti_wrap(p.x,int(rect.z),mode%3u),ti_wrap(p.y,int(rect.w),(mode/3u)%3u));
    uint2 xy;
    if(rect.x<16384u){
        uint w,h;
        TI_ALPHA_PAGE(tex).GetDimensions(w,h);
        uint x=rect.x+uv.x+uv.y*rect.z;
        xy=uint2(x%w,x/w+rect.y);
    }else{
        uint index=rect.y+uv.x/blocks.x+(uv.y/blocks.y)*((rect.z+blocks.x-1u)/blocks.x);
        xy=uint2(index%blocks.z,index/blocks.z)*blocks.xy+uv%blocks.xy;
    }
    return TI_ALPHA_PAGE(tex).Load(int3(xy,0)).a;
}
float ti_sample_alpha(uint tex,uint4 rect,float4 tr,float4 scale,uint4 blocks,float2 uv){
    uv*=scale.xy;
    uv=tr.xy+float2(tr.z*uv.x-tr.w*uv.y,tr.w*uv.x+tr.z*uv.y);
    uint mode=uint(scale.w);
    float2 p=uv*rect.zw;
    if((mode/9u)%2u!=0)return ti_alpha_texel(tex,rect,blocks,int2(floor(p)),mode);
    p-=0.5f;
    int2 q=int2(floor(p));
    float2 t=frac(p);
    return lerp(lerp(ti_alpha_texel(tex,rect,blocks,q,mode),ti_alpha_texel(tex,rect,blocks,q+int2(1,0),mode),t.x),
                lerp(ti_alpha_texel(tex,rect,blocks,q+int2(0,1),mode),ti_alpha_texel(tex,rect,blocks,q+1,mode),t.x),t.y);
}
