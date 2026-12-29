// Intersect the selected panel, mesh triangle or sky with a BSDF draw.
// The connection is in the product space of emitter identity and direction.
float ti_emitter_pdf(uint key,uint kind,float3 pos,float3 d,out float distance,out float2 bary){
    bary=0;
    distance=0;
    if(kind<3u)return 0;
    if(kind==6u){
        distance=3.402823466e38f;
        return ti_sky_density(d);
    }
    float3 center=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz;
    float3 e=TI_LOAD(emitters,ti_emitter_at(key,2)).xyz;
    float3 f=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
    float3 area=cross(e,f);
    float det=dot(area,d);
    if(det==0 || (kind!=5u && det>0))return 0;
    float t=dot(area,center-pos)/det;
    if(!(t>0))return 0;
    float3 offset=pos-center+t*d;
    float2 uv=float2(dot(cross(offset,f),area),dot(cross(e,offset),area))/dot(area,area);
    if(kind==3u){
        if(any(abs(uv)>0.5f))return 0;
    }else{
        uv+=1.0f/3.0f;
        bary=uv;
        if(any(uv<0)||uv.x+uv.y>1)return 0;
        det*=0.5f;
    }
    float pdf=t*t/abs(det);
    if(!isfinite(pdf))return 0;
    distance=t;
    return pdf;
}
struct TiPair {
    float4 light_ray,light_pdf,scatter_pdf,visibility;
};
float2 ti_path_random(uint2 p,uint domain){
    return ti_path_sample(p,domain,settings.features.x,settings.options.w);
}
TiPair ti_pair(TiHit hit,TiLobes l,float3 view,TiScatter x,uint2 pxy,uint bounce,uint index){
    TiPair p=(TiPair)0;
    if(settings.region.z==0u)return p;
    float2 select_uv=ti_path_sample(pxy,settings.layout_info.x,bounce,index);
    float2 uv=ti_path_sample(pxy,settings.layout_info.y,bounce,index);
    float weight;
    uint key=ti_select_source(hit.position,hit.normal,select_uv,weight);
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
    float id=TI_LOAD(emitters,ti_emitter_at(key,4)).x;
    TiEmitterRay r=ti_light_ray(key,kind,hit.position,uv-0.5f);
    float mass=rcp(weight);
    uint2 face=uint2(hit.obj,hit.prim);
    if(r.distance_to_light>0){
        float a=kind<3u && !r.direct_only?1:r.density;
        float b=kind<3u?0:ti_bsdf_pdf(l,view,r.direction,hit.normal);
        p.light_ray=float4(r.direction,r.distance_to_light);
        p.light_pdf=float4(mass*a,mass*b,ti_power(a,b),id);
        p.visibility.x=ti_light_visibility(hit.position,face,r);
    }
    if(x.pdf>0){
        float t;
        float2 bary;
        float pdf=ti_emitter_pdf(key,kind,hit.position,x.dir,t,bary);
        if(x.delta!=0u)pdf=0;
        p.scatter_pdf=float4(mass*x.pdf,mass*pdf,ti_power(x.pdf,pdf),t);
        if(t>0){
            r.direction=x.dir;r.distance_to_light=t;
            p.visibility.y=ti_light_visibility(hit.position,face,r);
        }
    }
    p.visibility.zw=float2(mass,kind);
    return p;
}
