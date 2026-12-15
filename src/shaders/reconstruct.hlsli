struct Params {
    float4 jitter;
    uint4 extent; // width, height, thin geometry detection, valid history length
    float4 stable; // clip-space plane above the moving water
    float4 water;
    float4 prior_water;
    float4 sea_x,sea_y,sea_w;
};
float4 texel(IMAGE img,int2 p,int2 dims) {
    return FETCH(img,clamp(p,int2(0,0),dims-1));
}
float4 linear_sample(IMAGE img,float2 p,int2 dims) {
    float2 q=floor(p);
    int2 i=int2(q);
    float2 f=p-q;
    return MIX(MIX(texel(img,i,dims),texel(img,i+int2(1,0),dims),f.x),
               MIX(texel(img,i+int2(0,1),dims),texel(img,i+1,dims),f.x),f.y);
}
float luma(float4 c) {
    // Include silhouette coverage even for black geometry on transparent UI.
    return dot(c,float4(0.225f,0.44f,0.085f,0.25f));
}
float4 fxaa(IMAGE img,int2 p,int2 dims){
    float4 center=FETCH(img,p);
    float nw=luma(texel(img,p-1,dims)), ne=luma(texel(img,p+int2(1,-1),dims));
    float sw=luma(texel(img,p+int2(-1,1),dims)), se=luma(texel(img,p+1,dims));
    float lo=min(luma(center),min(min(nw,ne),min(sw,se)));
    float hi=max(luma(center),max(max(nw,ne),max(sw,se)));
    if(hi-lo<max(0.0312f,hi*0.125f)) return center;
    float2 dir=float2(sw+se-nw-ne,nw+sw-ne-se);
    float bias=max((nw+ne+sw+se)/32.0f,1.0f/128.0f);
    dir=clamp(dir/(min(abs(dir.x),abs(dir.y))+bias),-8.0f,8.0f);
    float2 uv=float2(p);
    float4 a=0.5f*(linear_sample(img,uv-dir/6.0f,dims)+linear_sample(img,uv+dir/6.0f,dims));
    float4 b=0.5f*a+0.25f*(linear_sample(img,uv-dir*0.5f,dims)+linear_sample(img,uv+dir*0.5f,dims));
    return luma(b)<lo || luma(b)>hi ? a:b;
}

/* SMAA */
/* TAA */
