// World-space photon proposals, not additive lighting. Every deposit
// represents a light subpath after at least one glossy interaction.
// Bounded deterministic buckets can lose proposals, never path energy:
// both NEE and continuation use the PDF of the actual chosen mixture.
#if TI_PHOTONS
uint ti_photon_slot(float3 pos,uint slot){
    uint3 q=asuint(int3(floor(pos/asfloat(TI_RAW(17).w))));
    uint h=ti_pcg(ti_pcg(ti_pcg(q.x)^q.y)^q.z);
    return 16u*(h%(settings.region.x*settings.region.y))+4u*slot;
}
#if TI_EMIT
float2 ti_photon_pair(inout uint state){
    state=ti_pcg(state);
    return float2(ti_scrambles(state).xy>>8u)*(1.0f/16777216.0f);
}
float4 ti_emit_photon(uint2 p){
    uint count=settings.region.z;
    if(count==0u)return 0;
    uint id=p.x+settings.region.x*p.y;
    uint seed=ti_pcg(ti_pcg(id^0x459d78a1u)^ti_pcg(settings.region.w)^settings.options.x);
#if TI_VCM
    seed=ti_pcg(seed^ti_pcg(settings.options.w));
#endif
    float xi=ti_photon_pair(seed).x;
    float inverseMass=1;
    uint key=0;
    if(count>1u)key=ti_static_draw(light_distribution,count,xi,inverseMass);
    float4 le=TI_LOAD(emitters,ti_emitter_at(key,0));
    if(le.w<3||le.w>5)return 0;
    float3 origin=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz;
    float3 a=TI_LOAD(emitters,ti_emitter_at(key,2)).xyz;
    float3 b=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
    float3 normal=cross(a,b);
    float area=length(normal);
    if(!(area>0))return 0;
    normal/=area;
    uint2 face=uint2(~0u,~0u);
    float2 uv=ti_photon_pair(seed);
    if(le.w==3)origin+=(uv.x-.5f)*a+(uv.y-.5f)*b;
    else{
        uv=sqrt(uv.x)*float2(1-uv.y,uv.y);
        origin+=(uv.x-1.0f/3)*a+(uv.y-1.0f/3)*b;
        float4 source=TI_LOAD(emitters,ti_emitter_at(key,4));
        face=uint2(source.yz);
        le.rgb*=ti_emitter_modulation(source,uv);
        area*=.5f;
        if(le.w==5){
            if(ti_photon_pair(seed).x<.5f)normal=-normal;
            area*=2;
        }
    }
    float3 flux=le.xyz*area;
#if TI_VCM
    // NEE-AT emitter, area and cosine emission. The projected
    // emission and directional cosine density cancel to pi.
    if(le.w!=3)flux*=ti_coverage(face.x,face.y,uv,false);
    uint depths=settings.features.y+1;
    uint stop=min(depths-1u,uint(ti_photon_pair(seed).x*depths));
    flux*=3.14159265f*inverseMass*float(depths);
#else
    uint stop=min(settings.features.y,6u);
#endif
    float3 axis=ti_axis(normal);
    float s,c;
    uv=ti_photon_pair(seed);
    sincos(6.28318530718f*uv.y,s,c);
    float3 d=sqrt(1-uv.x)*normal+sqrt(uv.x)*(axis*c+cross(normal,axis)*s);
    TiMedia media=ti_media(asfloat(TI_RAW(1).x));
    [loop]for(uint step=0;step<=stop;step++){
        TiHit hit;
        if(!ti_closest_from(origin,d,0,3.402823466e38f,255u,face,hit))break;
        float4 m[16],coord;
        float3 dn[2];
        if(!ti_path_material(hit,-d,0,(TiFootprint)0,dn,m,coord))break;
        TiInterface boundary=ti_surface_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0,m[1].w);
        TiLobes l=ti_material_lobes(m,hit.normal,-d,boundary);
#if TI_VCM
        if((uint(m[1].w)&2u)!=0u)break;
        flux*=ti_beer(ti_volume(media),hit.t,true);
        if(step==stop){
            if(!ti_connectable(l,media)||!all(isfinite(flux))||!any(flux>0))return 0;
            ti_deposit(id,hit,-d,flux,step);
            return float4(hit.position,1);
        }
#else
        flux*=ti_beer(ti_volume(media),hit.t,false);
        if(l.diffuse>0.5f){
            if(step==0u)break;
            float energy=ti_luma(flux);
            if(!(energy>0 && isfinite(energy)))break;
            // Four independent slots. Rotate priorities by frame and
            // resolve races with atomic max instead of last-writer wins.
            uint n=settings.region.x*settings.region.y;
            uint score=1u+(id+ti_pcg(settings.region.w)%n)%n;
            uint base=16u*(n+id);
            // If the last interface nearly touches the receiver, connecting
            // to its exact vertex across the gather radius would produce
            // tangential directions. Extend the incident line so a nearby
            // sample retains the outgoing direction of that interface.
            float3 endpoint=hit.position-d*max(hit.t,6*asfloat(TI_RAW(17).w));
            photon_grid.Store4(base,uint4(asuint(endpoint),hit.obj));
            photon_grid.InterlockedMax(ti_photon_slot(hit.position,ti_pcg(seed)&3u),score);
            return float4(hit.position,energy);
        }
        if(max(m[1].x,m[8].z)<0.5f||m[1].y>0.65f)break;
#endif
        float2 uv1=ti_photon_pair(seed);
        float2 uv2=ti_photon_pair(seed);
        TiScatter x=ti_sample_bsdf(l,hit.normal,-d,uv1,uv2);
        if(!(x.pdf>0))break;
        float3 matte;
        flux*=ti_response(m,l,hit.normal,-d,x.dir,x.delta!=0u,matte)/x.pdf;
        if(x.through!=0u){
            if(!ti_cross(media,boundary,hit.obj))break;
            // Remove only the camera radiance conversion that was applied.
            if(l.thin==0u && (uint(m[1].w)&TI_GLASS_BSDF)==0u)flux/=l.eta*l.eta;
        }
        origin=ti_scatter_origin(hit,x.through!=0u,l.thin==0u,-d,media.depth>0u);
        d=x.dir;
        face=uint2(hit.obj,hit.prim);
    }
    return 0;
}
#elif !TI_VCM
float4 ti_photon_guide(TiHit hit,TiLobes l){
    if(l.diffuse<0.5f||l.glass>0||l.back>0)return 0;
    uint n=settings.region.x*settings.region.y;
    float radius=asfloat(TI_RAW(17).w);
    float4 sum=0;
    [unroll]for(uint i=0;i<4;i++){
        uint score=photon_grid.Load(ti_photon_slot(hit.position,i));
        if(score==0)continue;
        uint key=(score-1u+n-ti_pcg(settings.region.w)%n)%n;
        uint4 vertex=photon_grid.Load4(16u*(n+key));
        if(vertex.w!=hit.obj)continue;
        float4 deposit=TI_LOAD(photons,uint2(key%settings.region.x,key/settings.region.x));
        float3 v=(hit.position-deposit.xyz)/radius;
        float weight=saturate(1-dot(v,v))*sqrt(deposit.w);
        // Connect the receiver to the glossy ray, then trace
        // the sampled continuation normally to validate actual visibility.
        float3 edge=asfloat(vertex.xyz)-hit.position;
        if(weight>0 && dot(edge,l.n)>0)sum+=weight*float4(normalize(edge),1);
    }
    float r=length(sum.xyz);
    if(!(r>0.85f*sum.w))return 0;
    return float4(sum.xyz/r,-0.12f*l.diffuse);
}
#endif
#endif
