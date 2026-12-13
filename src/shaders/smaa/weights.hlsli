// SMAA 1x, high preset. Derived from Jimenez et al., https://github.com/iryoku/smaa
// See LICENSE.txt in this directory. Coordinates are in texels, centered on integers.
// AreaTex.bin contains the first 160x80 RG8 subtexture (zero subsample offset).
// SearchTex.bin contains the packed 64x16 R8 search table, stored below it on GPU.
float contrast(float4 a,float4 b) {
    float4 d=abs(a-b);
    return max(max(d.r,d.g),max(d.b,d.a));
}
float4 edge_mask(IMAGE img,int2 p,int2 dims) {
    int2 x=int2(1,0), y=int2(0,1);
    float4 c=FETCH(img,p),l=texel(img,p-x,dims),t=texel(img,p-y,dims);
    float dx=contrast(c,l),dy=contrast(c,t);
    if(max(dx,dy)<0.1f) return float4(0,0,0,0);
    float strongest=max(max(dx,dy),max(contrast(c,texel(img,p+x,dims)),contrast(c,texel(img,p+y,dims))));
    strongest=max(strongest,max(contrast(l,texel(img,p-2*x,dims)),contrast(t,texel(img,p-2*y,dims))));
    float threshold=max(0.1f,0.5f*strongest);
    return float4(dx>=threshold?1.0f:0.0f,dy>=threshold?1.0f:0.0f,0,0);
}
float2 area_lookup(IMAGE lut,float2 p) {
    return linear_sample(lut,p,int2(160,80)).rg;
}
// A quarter-texel offset encodes two binary edges into one bilinear fetch.
float2 decode_crossing(float2 e) {
    return round(float2(e.x*abs(5.0f*e.x-3.75f),e.y));
}
// Return distance, whether the search ran out of steps, and the last north edge.
float3 diag_end(IMAGE mask,float2 p,float2 dir,bool second,int2 dims) {
    if(second) p.x+=0.25f;
    float2 e=float2(0,0);
    for(int i=0;i<8;i++) {
        p+=dir;
        e=linear_sample(mask,p,dims).rg;
        if(second) e=decode_crossing(e);
        if(e.x+e.y<=1.8f) return float3(float(i),0,e.y);
    }
    return float3(7,1,e.y);
}
float2 diagonal(IMAGE mask,IMAGE lut,int2 pos,float west,int2 dims) {
    float2 p=float2(pos),w=float2(0,0);
    float3 a=float3(0,0,0);
    if(west>0.0f) a=diag_end(mask,p,float2(-1,1),false,dims);
    float3 b=diag_end(mask,p,float2(1,-1),false,dims);
    float2 d=float2(a.x+a.z,b.x);
    if(d.x+d.y>2.0f) {
        float2 u=decode_crossing(linear_sample(mask,p+float2(-d.x-0.75f,d.x),dims).rg);
        float2 v=decode_crossing(linear_sample(mask,p+float2(d.y+1.0f,-d.y-0.25f),dims).rg);
        float2 ends=float2(u.x+2.0f*u.y,v.x+2.0f*v.y)*(1.0f-float2(a.y,b.y));
        w+=area_lookup(lut,float2(80,0)+20.0f*ends+d);
    }
    a=diag_end(mask,p,float2(-1,-1),true,dims);
    b=float3(0,0,0);
    if(texel(mask,pos+int2(1,0),dims).r>0.0f) b=diag_end(mask,p,float2(1,1),true,dims);
    d=float2(a.x,b.x+b.z);
    if(d.x+d.y>2.0f) {
        int2 l=pos-int2(int(d.x),int(d.x));
        int2 r=pos+int2(int(d.y)+1,int(d.y));
        float u=2.0f*texel(mask,l-int2(1,0),dims).g+texel(mask,l-int2(0,1),dims).r;
        float2 v=texel(mask,r,dims).rg;
        float2 ends=float2(u,2.0f*v.y+v.x)*(1.0f-float2(a.y,b.y));
        w+=area_lookup(lut,float2(80,0)+20.0f*ends+d).gr;
    }
    return w;
}
// Orthogonal pseudo-gather in two-pixel steps, followed by exact end correction.
float search_end(IMAGE mask,IMAGE lut,float2 p,float2 axis,float sign_dir,int channel,int2 dims) {
    float x=sign_dir<0.0f?-0.25f:1.25f;
    float2 e=float2(0,1);
    for(int i=0;i<16;i++) {
        e=linear_sample(mask,p+x*axis-0.125f*axis.yx,dims).rg;
        if(channel==1) e=e.yx;
        x+=2.0f*sign_dir;
        if(e.y<=0.8281f||e.x!=0.0f) break;
    }
    float2 at=float2(32,-32)*e+float2(sign_dir<0.0f?0:33,32);
    at=clamp(at,float2(0,0),float2(63,15))+float2(0,80);
    float extra=linear_sample(lut,at,int2(160,96)).r*(255.0f/127.0f);
    return x-sign_dir*(3.25f-extra);
}
float2 orthogonal(IMAGE mask,IMAGE lut,float2 p,int channel,int2 dims) {
    float2 t=channel==0?float2(1,0):float2(0,1);
    float2 n=t.yx;
    float2 ends=float2(search_end(mask,lut,p,t,-1.0f,channel,dims),
                       search_end(mask,lut,p,t, 1.0f,channel,dims));
    float2 l=p+t*ends.x,r=p+t*(ends.y+1.0f);
    float2 crossing=float2(linear_sample(mask,l-0.25f*n,dims)[channel],
                           linear_sample(mask,r-0.25f*n,dims)[channel]);
    float2 d=abs(round(ends));
    float2 w=area_lookup(lut,16.0f*round(4.0f*crossing)+sqrt(d));
    // Attenuate the near end at corners, splitting the correction at a tie.
    float2 near_end=step(d,d.yx);
    float2 k=0.75f*near_end/(near_end.x+near_end.y);
    float2 left=float2(linear_sample(mask,l+n,dims)[channel],linear_sample(mask,l-2.0f*n,dims)[channel]);
    float2 right=float2(linear_sample(mask,r+n,dims)[channel],linear_sample(mask,r-2.0f*n,dims)[channel]);
    return w*saturate(1.0f-k.x*left-k.y*right);
}
float4 blend_weights(IMAGE mask,IMAGE lut,int2 p,int2 dims){
    float2 e=FETCH(mask,p).rg;
    float4 w=float4(0,0,0,0);
    if(e.g>0.0f){
        w.rg=diagonal(mask,lut,p,e.r,dims);
        if(w.r+w.g>0.0f)return w;
        w.rg=orthogonal(mask,lut,float2(p),0,dims);
    }
    if(e.r>0.0f) w.ba=orthogonal(mask,lut,float2(p),1,dims);
    return w;
}
float4 neighborhood(IMAGE color,IMAGE weights,int2 p,int2 dims) {
    int2 x=int2(1,0), y=int2(0,1);
    float4 w=FETCH(weights,p), c=FETCH(color,p);
    float2 h=float2(texel(weights,p+x,dims).a,w.b);
    float2 v=float2(texel(weights,p+y,dims).g,w.r);
    bool horizontal=max(h.x,h.y)>max(v.x,v.y);
    float2 pair=horizontal?h:v;
    if(pair.x+pair.y<1e-5f) return c;
    int2 dir=horizontal?x:y;
    float4 a=MIX(c,texel(color,p+dir,dims),pair.x);
    float4 b=MIX(c,texel(color,p-dir,dims),pair.y);
    return (pair.x*a+pair.y*b)/(pair.x+pair.y);
}
