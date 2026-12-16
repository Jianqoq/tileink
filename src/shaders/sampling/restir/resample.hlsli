// Change of variables and pairwise GRIS. A candidate is evaluated at
// both receivers even if its partner has zero weight.
struct TiShift {
#if TI_GEOMETRY_POOL
    uint2 endpoint;
#endif
#if TI_SPARSE
    float4 hit;
    float4 shifted;
    float4 sig;
#endif
    float4 record;
    float age;
    float4 home;
    float4 away;
    float local_target;
};
TiShift ti_change(TiPool x,float4 u,float4 z,float4 sig,float4 rev){
    TiShift v;
#if TI_GEOMETRY_POOL
    v.endpoint=x.endpoint;
#endif
    v.record=x.record;
    v.age=x.color.w;
    v.home=float4(u.xyz,ti_luma(u.xyz));
    v.away=float4(0,0,0,0);
    v.local_target=0.0f;
#if TI_SPARSE
    v.hit=u;
    v.shifted=z;
    v.sig=sig;
#endif
    if(x.record.x>0.0f&&all(sig==rev)&&u.w>0.0f&&z.w>0.0f){
        float j=z.w/u.w;
        if(j>=1.17549435e-38f&&isfinite(j)){
            v.local_target=ti_luma(z.xyz);
            v.away=float4(z.xyz,v.local_target)*j;
        }
    }
    return v;
}
#if !TI_SPARSE
TiShift ti_shift(TiConfig c,TiPool x,TI_IMAGE a,TI_IMAGE b,uint2 p,uint2 q){
    uint k=2u*uint(x.record.x);
    float4 zero=float4(0,0,0,0);
    if(k==0u)return ti_change(x,zero,zero,zero,zero);
    return ti_change(x,TI_LOAD(a,ti_plane(c,p,k)),TI_LOAD(b,ti_plane(c,q,k)),
        TI_LOAD(a,ti_plane(c,p,k+1u)),TI_LOAD(b,ti_plane(c,q,k+1u)));
}
#endif
float ti_share(float here,float there,float a,float b,float margin,bool central){
    if(here<=0.0f)return 0.0f;
    float scale=max(here,there);
    float x=here/scale*a;
    return (central?margin:0.0f)+(1.0f-margin)*(x/(x+there/scale*b));
}
TiPool ti_pair(TiConfig c,TiShift x,TiShift y,float u){
    float a=x.record.y,b=y.record.y,d=c.rules.w;
    float ax=ti_share(x.home.w,x.away.w,a,b,d,true)*x.record.z;
    float by=ti_share(y.home.w,y.away.w,b,a,d,false)*y.record.z;
    float4 left=x.home*ax,right=y.away*by;
    float sum=left.w+right.w;
    float m=min(a+b,16777216.0f);
    TiPool result;
#if TI_GEOMETRY_POOL
    result.endpoint=0;
#endif
    result.record=float4(0,m,0,0);
    result.color=float4(0,0,0,0);
#if TI_SPARSE
    result.hit=result.color;
    result.sig=result.color;
#endif
    if(sum>0.0f){
        bool take=right.w>0.0f&&(left.w==0.0f||u*sum<right.w);
#if TI_SPARSE
#if TI_GEOMETRY_POOL
        result.endpoint=take?y.endpoint:x.endpoint;
#endif
        result.hit=take?y.shifted:x.hit;
        result.sig=take?y.sig:x.sig;
#endif
        result.record=take?y.record:x.record;
        result.record.y=m;
        result.record.z=sum/(take?y.local_target:x.home.w);
        float4 rgb=take?y.away:x.home;
        result.color=float4(c.features.w!=0u?left.xyz+right.xyz:rgb.xyz*(sum/rgb.w),take?y.age:x.age);
    }
    return result;
}
#if TI_STAGE==3
int2 ti_neighbor(TiConfig c,uint2 p,uint i
#if TI_EXTRA
    ,TI_IMAGE pattern
#endif
){
    uint round_id=c.options.z;
    uint seed=ti_pcg(ti_pcg(c.region.w^c.options.x)^round_id);
#if TI_EXTRA
    int2 sign_xy=int2((seed&1u)?-1:1,(seed&2u)?-1:1);
    bool transpose_xy=(seed&4u)!=0u;
    int n=64-2*int(round_id);
    // Reduce before reflection so neither operand of % can be negative.
    // A broken reciprocal pair can otherwise leave one output unwritten
    // or give two threads ownership of the same pixel.
    int2 cell=int2((transpose_xy?p.yx:p)%uint(n));
    int2 uv=(n+cell*sign_xy+int2((seed>>4u)&4095u,(seed>>16u)&4095u))%n;
    uv.y+=int(round_id)*64;
    int2 delta=(int2(TI_LOAD(pattern,uv).xy*255.0f+0.5f)-128)*sign_xy;
    return int2(p)+(transpose_xy?delta.yx:delta);
#else
    uint k=ti_pcg(seed^i);
    int r=int(ceil(c.gates.w));
    uint span=uint(2*r+1);
    return int2(p)+int2(k%span,(k>>16u)%span)-r;
#endif
}
#endif
