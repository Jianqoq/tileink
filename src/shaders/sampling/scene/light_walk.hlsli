// The canonical prefix lives in random-number space. Re-evaluate the
// geometry at the current receiver. Never store a previous world-space
// direction, area, face or visibility in a temporal reservoir.
struct TiLightWalk {
    float3 position;
    float3 normal;
    uint2 face;
    float transmission;
    float density;
    float importance;
    uint seed;
    uint segments;
    uint delta_mask;
#if TI_LIGHT_STRATEGY == 3
    float3 connection; // d^2, projected cosines at the source and destination
    float forward_pdf;
#endif
};

#if TI_LIGHT_STRATEGY != 0
uint ti_path_seed(uint2 p,uint index){
    uint base=ti_pcg(ti_pcg(settings.options.x^0x257f13abu)^settings.region.w);
    return ti_pcg(ti_pcg(ti_pcg(base^p.x)^p.y)^index);
}
uint ti_path_index(uint key,uint count){
    uint r=ti_pcg(key),threshold=(0u-count)%count;
    [loop]for(uint k=1u;r<threshold;k++)r=ti_pcg(key+k);
    return r%count;
}
float4 ti_path_record(TiLightWalk w){
    return float4(float(w.seed&65535u),float(w.seed>>16u),float(w.segments),0.0f);
}
// Area reconnection. Uniform live instance, uniform triangle, uniform
// barycentrics. Convert area to the *current* receiver's solid angle.
// Keep the prefix PDF separate from the light-selection reservoir weight.
bool ti_light_connect(inout TiLightWalk w,uint key,float2 u){
    uint objects_count=uint(ti_table(objects,0u).x);
    uint obj=ti_path_index(key^0xb62149a3u,objects_count);
    uint count=uint(ti_table(objects,1u+5u*obj).y);
    uint prim=ti_path_index(key^0x31f97d8bu,count);
    uint2 to=uint2(obj,prim);
    if(all(to==w.face))return false;
    float3 a,e,f;
    ti_triangle_edges(obj,prim,a,e,f);
    float2 uv=sqrt(u.x)*float2(1.0f-u.y,u.y);
    float3 end=a+e*uv.x+f*uv.y;
    float3 v=end-w.position,area=cross(e,f);
    float d2=dot(v,v),projected=abs(dot(area,v));
    if(!(d2>0.0f && projected>0.0f))return false;
    float inv_d=rsqrt(d2);
    float pdf=ti_relay_density(d2,0.5f*projected*inv_d,objects_count,count);
    if(!(pdf>0.0f && isfinite(pdf)))return false;
    float3 normal=normalize(area);
    float forward=abs(dot(w.normal,v))*inv_d;
    float reverse=abs(dot(normal,v))*inv_d;
    float coverage=ti_coverage(obj,prim,uv,false);
    uint mask=settings.layout_info.z;
    if(mask!=0u && coverage>0.0f)
        coverage*=ti_transmittance(w.position,v,0.0f,1.0f,w.face,to,mask);
    w.transmission*=coverage;
    w.density*=pdf;
    // Bound the proxy at both grazing footprints. Do not cull a
    // candidate that could reconnect at a neighboring receiver.
    w.importance*=clamp(forward/pdf,0.02f,8.0f);
#if TI_LIGHT_STRATEGY == 3
    w.connection=float3(d2,forward,reverse);
    w.forward_pdf=pdf;
#endif
    w.position=end;
    w.normal=dot(normal,v)>0.0f?-normal:normal;
    w.face=to;
    return true;
}
struct TiWalkState{
    float3 view;
#if TI_PREFIX==4
    float2 bary;
    float distance;
    float2 cone;
    TiMedia media;
    TiFootprint footprint;
#endif
};
// Replay a hemisphere variate instead of reconnecting an old ray hit.
// The surface normal faces the previous vertex, including on back faces.
bool ti_light_step(inout TiLightWalk w,float2 u,uint key,uint2 pixel,uint bounce,inout TiWalkState state){
#if TI_PREFIX>=3
#if TI_PREFIX==4
    TiHit hit;
    hit.obj=w.face.x;
    hit.prim=w.face.y;
    hit.position=w.position;
    hit.normal=w.normal;
    hit.uv=state.bary;
    hit.t=state.distance;
    float4 m[16],uv;
    float3 dn[2];
#if TI_ATLAS==4
    uint2 size=settings.region.xy;
    if(bounce==1u && TI_LOAD(surface_inputs,pixel+uint2(2,3)*size).w>0){
        [unroll]for(uint j=0;j<16;j++)m[j]=TI_LOAD(surface_inputs,pixel+uint2(j%4,j/4)*size);
        float4 attr[9];
        float3 unused;
        ti_attributes(hit,false,state.view,state.cone.x,state.footprint,dn,unused,attr);
    }else
#endif
    if(!ti_path_material(hit,state.view,state.cone.x,state.footprint,dn,m,uv))return false;
    if(bounce==1u && TI_RAW(4u).x!=0u && !ti_interior(state.media,hit.position,state.view,w.face))return false;
    TiInterface boundary=ti_boundary(state.media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0);
    TiLobes lobes=ti_material_lobes(m,w.normal,state.view,boundary);
#else
    TiLobes lobes=ti_uniform_lobes(w.normal);
#endif
    float2 choices=float2(ti_unit(ti_pcg(key^0x438926fbu)),ti_unit(ti_pcg(key^0x8b35d129u)));
    TiScatter pick=ti_sample_bsdf(lobes,w.normal,state.view,u,choices);
    if(!(pick.pdf>0.0f))return false;
    float3 dir=pick.dir;
    w.density*=pick.pdf;
    w.delta_mask|=pick.delta<<(bounce-1u);
#else
    float z=u.x, r=sqrt(1.0f-z*z);
    float s,c;
    sincos(6.28318530718f*u.y,s,c);
    float3 dir=float3(r*c,r*s,z);
    if(dot(dir,w.normal)<0.0f)dir=-dir;
    w.density*=0.15915494309f;
#endif
    TiHit h;
    float3 start=w.position;
#if TI_PREFIX==4
    // A reflection embedded in a solid must leave from the same side
    // during candidate selection and final replay.
    start=ti_scatter_origin(hit,pick.through!=0u,m[8].w>0,state.view,bounce>1u && state.media.depth>0u);
#endif
    if(!ti_closest_from(start,dir,0.0f,3.402823466e+38f,255u,w.face,h))return false;
#if TI_PREFIX==4
    if(pick.through!=0u && !ti_cross(state.media,boundary,w.face.x))return false;
    state.bary=h.uv;
    state.distance=h.t;
    state.footprint=ti_scattered_frame(state.footprint,state.view,lobes,dn,pick,h);
    state.cone=ti_advance_cone(state.cone,h.t,pick.spread,pick.through!=0u && lobes.thin==0u?lobes.eta:1.0f);
#endif
    state.view=-dir;
#if TI_PREFIX == 4
    // GI scores diffuse return at one relay. PT scores the whole sampled
    // prefix including specular paths. These bounded targets only choose
    // proposals. The integrator re-evaluates the complete BSDF/PDF ratio.
    uint family=TI_RAW(1u).w;
    if(family!=0u){
        float base=ti_luma(saturate(m[0].rgb));
        float diffuse=base*(1-saturate(m[1].x))*(1-saturate(m[8].z));
        float power=diffuse*abs(dot(dir,w.normal))*0.31830988618f/max(1e-8f,pick.pdf);
        if(family==2u)power+=lerp(0.04f,base,max(m[1].x,m[8].z));
        w.importance*=clamp(power,0.02f,8.0f);
    }else
#endif
    w.importance*=max(0.1f,abs(dot(dir,w.normal)));
    w.position=h.position;
    w.normal=h.normal;
    w.face=uint2(h.obj,h.prim);
    return true;
}
#endif

TiLightWalk ti_light_walk(float3 pos,float3 n,uint2 face,uint seed,uint segments,uint2 pixel){
    TiLightWalk w=(TiLightWalk)0;
    w.position=pos; w.normal=n; w.face=face;
    w.transmission=1.0f; w.density=1.0f; w.importance=1.0f;
    w.seed=seed; w.segments=segments;
#if TI_LIGHT_STRATEGY != 0
    float4 camera=asfloat(TI_RAW(2u));
    float3 view=camera.w==0.0f?-camera.xyz:normalize(camera.xyz-pos);
    if(dot(n,view)<0.0f)view=-view;
    TiWalkState state=(TiWalkState)0;
    state.view=view;
#if TI_PREFIX==4
    state.media=ti_media(1.0f);
    state.cone=ti_camera_cone(pos);
    state.footprint=ti_camera_frame(pos,view,n);
    state.bary=TI_LOAD(receivers,pixel+uint2(0,settings.region.y)).zw;
#endif
    [loop]for(uint i=1u;i<w.segments;i++){
        uint key=ti_pcg(seed^ti_pcg(i));
        float2 u=float2(ti_unit(ti_pcg(key)),ti_unit(ti_pcg(key^0xc45d1327u)));
        bool valid;
#if TI_PREFIX == 1
        if(i+1u==w.segments)valid=ti_light_connect(w,key,u);
        else
#endif
        valid=ti_light_step(w,u,key,pixel,i,state);
        if(!valid || !(w.density>0.0f && isfinite(w.density))){
            w.density=0.0f;
            w.transmission=0.0f;
            break;
        }
    }
#endif
    return w;
}
