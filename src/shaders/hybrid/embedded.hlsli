// Diffuse energy inside a closed dielectric (D89). An ordinary
// straight shadow ray cannot connect to a lamp beyond a refracting
// boundary. Continue through it, with the optical ray's current stack.
// Direct emitters are counted by NEE until a direction-changing event.
float3 hy_embedded(TiHit hit,HySurface m,float3 v,TiMedia media,uint seed,uint layers,out float firstT) {
    firstT=HY_INF;
    float3 value=0;
    float3 beta=1;
    uint matte=0u;
    uint events=2u*layers+media.depth+TI_RAW(20u).w;
    float2 cone=ti_camera_cone(hit.position);
    [loop]for(;;) {
        float nv=saturate(dot(m.n,v));
        bool volume=(m.boundary&2u)!=0u;
        bool inside=media.depth>0u;
        bool interfaceHit=m.transmit>0 && m.metal<1;
        bool through=false;
        float3 d;
        float eta=1;
        float2 u=hy_draw(seed);
        if(interfaceHit) {
            if(events==0u)break;
            events--;
            float3 h=hy_micro(m,v,u);
            TiInterface event=ti_surface_boundary(media,hit.obj,(m.boundary&1u)!=0u,m.eta,volume,float((m.boundary&4u)<<2u));
            eta=event.from_ior/event.to_ior;
            float cosT;
            float f=ti_glass_fresnel(volume?saturate(dot(v,h)):nv,eta,cosT);
            if(event.op==0u)f=2*f/(1+f);
            // The probability cancels the Fresnel term. TIR leaves the
            // stack unchanged. Both lobes sample the same visible normal.
            through=hy_next(seed)>=f && f<1;
            if(through) {
                uint charge=event.op==2u?0u:1u;
                if(charge>layers)break;
                layers-=charge;
                d=volume?refract(-v,h,eta):-v;
                if(dot(d,d)<0.5f)break;
                if(!ti_cross(media,event,hit.obj))break;
                beta*=m.color*((1-m.metal)*m.transmit);
            }else d=reflect(-v,h);
            if(!through || volume)beta*=hy_escape(m,nv,abs(dot(m.n,d)));
        }else{
            if(matte>=2u)break;
            ++matte;
            if(matte>1u)beta*=hy_diffuse(m);
            beta*=hy_matte_weight(m,nv);
            d=hy_cone(m.n,sqrt(1-u.y),u.x);
        }
        if((through?-1:1)*dot(m.g,d)<=0 || !any(beta>0))break;
        d=normalize(d);
        float3 origin=ti_scatter_origin(hit,through,volume,v,inside);
        TiHit next;
        if(!hy_closest(origin,d,uint2(hit.obj,hit.prim),m.g,next)){
            if(interfaceHit && media.depth==0u)value+=beta*hy_sky(d);
            break;
        }
        if(matte==1u && !interfaceHit)firstT=next.t;
        if(media.depth>0u)beta*=ti_beer(ti_volume(media),next.t,true);
        cone=ti_advance_cone(cone,next.t,m.rough*m.rough,through && volume?eta:1);
        hit=next;
        v=-d;
        m=hy_decode(hit,v,false,cone.x);
        if(interfaceHit)value+=beta*m.emission;
        if(m.live<=0)break;
        if(m.transmit>0 && m.metal<1)continue;
        float3 unused;
        value+=beta*hy_sample_light(m,hit.position,v,uint2(hit.obj,hit.prim),seed,false,unused,false,false,true);
        if(!any(hy_diffuse(m)>0))break;
    }
    return hy_clean(value);
}
