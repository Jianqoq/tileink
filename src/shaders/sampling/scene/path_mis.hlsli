// Two draws conditional on the SAME sampled BVH leaf. ID probability is
// common to both techniques. ReSTIR normalization is not a directional PDF.
float ti_power(float a,float b){
    float scale=max(a,b);
    if(!(scale>0))return 0;
    float2 ab=float2(a,b)/scale;
    return ab.x*ab.x/dot(ab,ab);
}
uint2 ti_sky_pixel(float3 d,uint w,uint h){
    // Evaluate radiance and MIS in the very same frame used for the draw.
    d=ti_sky_rotate(d,-settings.sky_rotation.xyz);
    const float pi=3.141592654f;
    uint y=min(h-1u,uint(acos(clamp(d.y,-1,1))*float(h)/pi));
    float longitude=any(d.xz!=0)?atan2(d.z,d.x):0;
    uint x=min(w-1u,uint(frac(longitude/(2*pi))*float(w)));
    return uint2(x,y);
}
float ti_sky_density(float3 d){
    uint w,h;
    sky.GetDimensions(w,h);
    w--;
    const float pi=3.141592654f;
    uint2 ij=ti_sky_pixel(d,w,h);
    uint x=ij.x,y=ij.y;
    float4 row=TI_LOAD(sky,uint2(w,y));
    float total=TI_LOAD(sky,uint2(w,h-1u)).z;
    float dy=row.z-(y>0?TI_LOAD(sky,uint2(w,y-1u)).z:0);
    float dx=TI_LOAD(sky,uint2(x,y)).w-(x>0?TI_LOAD(sky,uint2(x-1u,y)).w:0);
    float imp=total>0 && row.x>0?(dy/total)*(dx/row.x)*float(w)/(row.y*2*pi):0;
    return total>0?lerp(imp,0.25f/pi,0.015625f):0.25f/pi;
}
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
float2 ti_path_sample(uint2 p,uint domain,uint bounce,uint index){
    uint4 opt=settings.options;
#if (TI_STANDALONE && !TI_LOCAL && (!TI_DEFERRED || TI_SINGLE_SOLID)) || (TI_DENSE_LOCAL && (TI_SURFACE_ONLY || TI_SINGLE_SOLID))
    // The single-sample net has log2(1) index bits.
    opt.y=0u;
#endif
    TiAddress address=ti_address(opt.x,p,settings.region.w,opt.y,domain,bounce,0u,opt.z);
#if TI_INTEGRATE
#if TI_DEFERRED
    // Dense, single-branch dispatch. All indices are in the base net.
    const uint branch=0u;
#else
    // A secondary branch shares the exact primary address. Subsequent
    // dimensions are scrambled independently, including BSDF selection.
    uint branch=index>>30u;
    if(branch!=0u){
        index&=0x3fffffffu;
        if(bounce>0u)address.point_key=ti_pcg(address.point_key^(0xd932dc6bu*branch));
    }
    if(index>=settings.features.z){
        address.point_key=ti_pcg(address.point_key^0x1e1b357du);
        index-=settings.features.z;
    }
#endif
#if TI_BLUE_PATH
    // Shift every point of a dyadic net by the same word. Leading bits
    // come from the STBN volume, lower bits retain per-pixel randomness.
    // Keep a separate toroidal translation per domain and per suffix.
    if(bounce<2u){
        uint2 tile=p>>5u;
        uint key=ti_pcg(address.key^(address.time_index>>5u)^(bounce>0u?branch:0u)*0x19a4c117u);
        uint shift=ti_pcg(ti_pcg(key^tile.x)^tile.y);
        uint3 pos=(uint3(p,address.time_index)+uint3(shift,shift>>5u,shift>>10u))&31u;
        uint2 rank=uint2(TI_LOAD(ti_mask,uint2(pos.x,pos.y+32u*pos.z)).xy*255.0f+0.5f);
        uint k=ti_pcg(address.point_key^address.time_index);
        uint n=ti_domain_index(index,k,opt.y);
        uint b=reversebits(n);
        // Anchor the scrambled zero to the blue-noise shift.
        uint2 net=ti_owen(uint3(b,ti_pascal(b),0),k).xy^ti_owen(uint3(0,0,0),k).xy;
        uint2 delta=net^((rank<<24u)|(ti_scrambles(k).xy>>8u));
        return float2(delta>>8u)*(1.0f/16777216.0f);
    }
#endif
    // Independently permute each 2D Sobol net. A common index (even with
    // per-dimension digital shifts) couples emitter choice to BSDF lobes.
    if(settings.features.w!=0u && domain!=TI_RAW(0).w){
        uint k=ti_pcg(address.point_key^settings.region.w);
        uint mask=(1u<<opt.y)-1u;
        uint n=(index*(k|1u)+ti_pcg(k))&mask;
        n^=n>>max(1u,opt.y/2u);
        address.sequence_id=1u;
        return ti_draw(address,n,false TI_STBN_USE).xy;
    }
#endif
    return ti_draw(address,index,false TI_STBN_USE).xy;
}
float2 ti_path_random(uint2 p,uint domain){
    return ti_path_sample(p,domain,settings.features.x,settings.options.w);
}
TiPair ti_pair(TiHit hit,TiLobes l,float3 view,TiScatter x,uint2 pxy,uint bounce,uint index){
    TiPair p=(TiPair)0;
    if(settings.region.z==0u)return p;
    float2 select_uv=ti_path_sample(pxy,settings.layout_info.x,bounce,index);
    float2 uv=ti_path_sample(pxy,settings.layout_info.y,bounce,index);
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
