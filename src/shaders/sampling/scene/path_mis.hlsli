// Two draws conditional on the SAME sampled BVH leaf. ID probability is
// common to both techniques. ReSTIR normalization is not a directional PDF.
float ti_power(float a,float b){
    float scale=max(a,b);
    if(!(scale>0))return 0;
    float2 ab=float2(a,b)/scale;
    return ab.x*ab.x/dot(ab,ab);
}
float ti_sky_density(float3 d){
    uint w,h;
    sky.GetDimensions(w,h);
    w--;
    const float pi=3.141592654f;
    uint y=min(h-1u,uint(acos(clamp(d.y,-1,1))*float(h)/pi));
    float longitude=any(d.xz!=0)?atan2(d.z,d.x):0;
    uint x=min(w-1u,uint(frac(longitude/(2*pi))*float(w)));
    float4 row=TI_LOAD(sky,uint2(w,y));
    float total=TI_LOAD(sky,uint2(w,h-1u)).z;
    float dy=row.z-(y>0?TI_LOAD(sky,uint2(w,y-1u)).z:0);
    float dx=TI_LOAD(sky,uint2(x,y)).w-(x>0?TI_LOAD(sky,uint2(x-1u,y)).w:0);
    float imp=total>0 && row.x>0?(dy/total)*(dx/row.x)*float(w)/(row.y*2*pi):0;
    return total>0?lerp(imp,0.25f/pi,0.015625f):0.25f/pi;
}
// Intersect the selected panel, mesh triangle or sky with a BSDF draw.
// The connection is in the product space of emitter identity and direction.
float ti_emitter_pdf(uint key,uint kind,float3 pos,float3 d,out float distance){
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
    uint4 opt=settings.options;
    TiAddress address=ti_address(opt.x,p,settings.region.w,opt.y,domain,settings.features.x,0u,opt.z);
    return ti_draw(address,opt.w,false TI_STBN_USE).xy;
}
TiPair ti_pair(TiHit hit,TiLobes l,float3 view,TiScatter x,uint2 pxy){
    TiPair p=(TiPair)0;
    if(settings.region.z==0u)return p;
    float2 select_uv=ti_path_random(pxy,settings.layout_info.x);
    float2 uv=ti_path_random(pxy,settings.layout_info.y);
    float weight;
    uint key=ti_light_bvh(hit.position,hit.normal,select_uv,weight);
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
    float id=TI_LOAD(emitters,ti_emitter_at(key,4)).x;
    TiEmitterRay r=ti_light_ray(key,kind,hit.position,uv-0.5f);
    float mass=rcp(weight);
    uint2 face=uint2(hit.obj,hit.prim);
    if(r.distance_to_light>0){
        float a=kind<3u?1:r.density;
        float b=kind<3u?0:ti_bsdf_pdf(l,view,r.direction,hit.normal);
        p.light_ray=float4(r.direction,r.distance_to_light);
        p.light_pdf=float4(mass*a,mass*b,ti_power(a,b),id);
        p.visibility.x=ti_light_visibility(hit.position,face,r);
    }
    if(x.pdf>0){
        float t;
        float pdf=ti_emitter_pdf(key,kind,hit.position,x.dir,t);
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
