// The same sparse continuation can put a colored outlier in both signals.
// Work on each NRD output in its own demodulated space, before restoring
// the receiver's albedo or F0. See docs/native/research-credits.md D1, D2,
// D14, D15, D20 and D21. No history or additional tracing is used here.
float3 hy_support_signal(uint2 p) {
    float3 c=TI_LOAD(hy_filtered,p).xyz;
#if HY_COMPOSE
    // REBLUR specular uses YCoCg. RELAX diffuse is already RGB.
    float rb=c.x-c.z;
    return float3(rb+c.y,c.x+c.z,rb-c.y);
#else
    return c;
#endif
}

float3 hy_joint_support(uint2 p,HySurface m,float3 center,float radius) {
    [branch]if(radius<=0 || !hy_joint_filtered(m) || !hy_joint(m))return center;
    float4 kernel=HY_SPEC_KERNEL;
    float4 weights=HY_SPEC_WEIGHT;
    float strength=smoothstep(0.f,1.f,m.rough*weights.y);
    float reach=round(radius*m.rough);
    if(reach<1 || strength<=0)return center;

    // Fixed orientations within a quad avoid turning spatial variance into
    // temporal shimmer. Offset the lobes so they sample different neighbors.
    uint phase=(p.x&1u)+2u*(p.y&1u);
#if HY_BASE
    phase+=2u;
#endif
    float sn,cs;
    sincos(float(phase&3u)*(HY_PI/8),sn,cs);
    float2 u=float2(cs,sn)*reach;
    float2 v=float2(-u.y,u.x);
    const float2 disk[8]={
        float2(1,0),float2(0,1),float2(-1,0),float2(0,-1),
        float2(.5f,.5f),float2(.5f,-.5f),float2(-.5f,.5f),float2(-.5f,-.5f)
    };

    float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    float width=max(1e-5f,hy_pixel_width(m.depth)*weights.z);
    float alpha=m.rough*m.rough;
    float centerY=ti_luma(center);
    // At least one ray per compatible 2x2 quad, up to full coverage.
    float coverage=max(0.25f,asfloat(TI_RAW(20u).z));
    float3 chroma=center*coverage;
#if HY_BASE
    float2 surfaceY=float2(centerY,1)*coverage;
#endif
    [loop]for(uint i=0;i<8u;++i) {
        uint2 q=uint2(int2(p)+int2(round(disk[i].x*u+disk[i].y*v)));
        if(any(q>=HY_SIZE))continue;
        HySurface n=hy_load(gbuf,q);
        float nd=dot(m.n,n.n);
        if(n.depth<=0 || nd<kernel.y || abs(m.metal-n.metal)>kernel.w ||
           !hy_joint_filtered(n) || !hy_joint(n))continue;

        float3 delta=TI_LOAD(receivers,hy_plane(q,3u)).xyz-pos;
        float separation=length(delta);
        float sin2=saturate(1-nd*nd);
        float height=0.5f*abs(dot(m.n+n.n,delta));
        float w=alpha/(sin2+alpha*(1-sin2));
        w*=exp2(-height/(width+separation*sqrt(sin2)));
#if HY_COMPOSE
        float other=n.rough*n.rough;
        float overlap=2*alpha*other/(alpha*alpha+other*other);
        w*=overlap*overlap;
#endif
        bool same=m.row==n.row && m.slot==n.slot;
        // A narrow surface may have no same-instance taps. Other materials
        // can inform illuminant chromaticity only within the receiver plane.
        // Never copy their brightness or combine front and rear layers.
        if(!same) {
            float alignment=saturate(dot(m.g,n.g));
            float plane=max(abs(dot(m.g,delta)),abs(dot(n.g,delta)));
            w*=alignment*saturate(1-plane/(width+separation*sqrt(1-alignment)));
        }
        if(w<=0)continue;
        float3 c=hy_support_signal(q);
        if(!all(isfinite(c)))continue;
        c=max(0,c);
#if HY_BASE
        // Preserve illumination discontinuities on otherwise flat receivers.
        float y=ti_luma(c);
        float similarity=min(centerY,y)/max(1e-10f,max(centerY,y));
        w*=similarity;
        // Unlike chroma, luminance can change abruptly within a single
        // receiver. Reject inconsistent brightness across a shadow edge.
        float s2=similarity*similarity;
        if(same)surfaceY+=w*s2*s2*float2(y,1);
#endif
        chroma+=w*c;
    }
    float energy=ti_luma(chroma);
    if(energy<=1e-8f)return center;
#if HY_BASE
    centerY=surfaceY.x/surfaceY.y;
#endif
    // A specular highlight can vary even on a single smooth plane.
    // Use its own post-REBLUR luminance, never that of a neighboring glint.
    return lerp(center,chroma*(centerY/energy),strength);
}
