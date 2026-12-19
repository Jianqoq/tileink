#if TI_CLUSTERED
#if TI_HYBRID_FILM
// The raster cluster bounds only cover sample zero. A newly exposed
// surface can be in a different depth slice, with the opposite normal.
// Cull only provably dark candidates, falling back to the tree above 8.
uint2 ti_film_lights(uint2 remaining,TiHit hit){
    uint2 mask=0;
    uint count=0;
    [loop]while(any(remaining) && count<=8u){
        uint word=remaining.x==0?1u:0u;
        uint bit=firstbitlow(remaining[word]);
        uint key=32u*word+bit;
        remaining[word]&=remaining[word]-1u;
        uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
        TiEmitterRay r=ti_light_ray(key,kind,hit.position,0);
        if(r.distance_to_light>0 && r.cone>0 && dot(hit.normal,r.direction)>0){
            mask[word]|=1u<<bit;
            count++;
        }
    }
    return mask;
}
#endif
// One 8x8 workgroup owns two depth slices. The group bounds include
// every covered receiver, even on partial tiles. No frame-sized light list.
groupshared uint ti_range[2];
groupshared uint ti_bounds[24];
groupshared uint ti_masks[4];

uint ti_ordered(float x){
    uint bits=asuint(x);
    return bits^((bits>>31)!=0?0xffffffffu:0x80000000u);
}
float ti_unorder(uint x){
    return asfloat(x^((x>>31)!=0?0x80000000u:0xffffffffu));
}
float3 ti_box(uint base){
    return float3(ti_unorder(ti_bounds[base]),ti_unorder(ti_bounds[base+1]),ti_unorder(ti_bounds[base+2]));
}
uint2 ti_cluster(uint2 p,uint lane){
    if(lane<24)ti_bounds[lane]=(lane%6u)<3u?0xffffffffu:0;
    if(lane<4)ti_masks[lane]=0;
    if(lane<2)ti_range[lane]=lane==0?0xffffffffu:0;
    GroupMemoryBarrierWithGroupSync();
    uint2 step_y=uint2(0,settings.region.y);
    float4 pos=0,n=0;
    if(all(p<settings.region.xy)){
        pos=TI_LOAD(primary_hits,p+TI_POSITION_PLANE*step_y);
        n=TI_LOAD(primary_hits,p);
    }
    bool hit=pos.w>0 && all(isfinite(n)) && all(isfinite(pos)) && n.w>=0;
    if(hit){
        InterlockedMin(ti_range[0],asuint(abs(n.w)));
        InterlockedMax(ti_range[1],asuint(abs(n.w)));
    }
    GroupMemoryBarrierWithGroupSync();
    uint slice=n.w>lerp(asfloat(ti_range[0]),asfloat(ti_range[1]),0.5f)?1u:0u;
    if(hit){
        [unroll]for(uint i=0;i<3;i++){
            uint b=slice*12+i;
            InterlockedMin(ti_bounds[b],ti_ordered(pos[i]));
            InterlockedMax(ti_bounds[b+3],ti_ordered(pos[i]));
            InterlockedMin(ti_bounds[b+6],ti_ordered(n[i]));
            InterlockedMax(ti_bounds[b+9],ti_ordered(n[i]));
        }
    }
    GroupMemoryBarrierWithGroupSync();
    uint word=lane>>5u,bit=1u<<(lane&31u);
    if((TI_RAW(23)[word]&bit)!=0u){
        uint kind=uint(TI_LOAD(emitters,ti_emitter_at(lane,0)).w);
        float4 a=TI_LOAD(emitters,ti_emitter_at(lane,1));
        float4 b=TI_LOAD(emitters,ti_emitter_at(lane,2));
        [unroll]for(uint z=0;z<2;z++){
            uint base=z*12;
            if(ti_bounds[base]!=0xffffffffu){
                float3 lo=ti_box(base),hi=ti_box(base+3);
                float3 axis=kind==0u?-a.xyz:a.xyz-(lo*0.5f+hi*0.5f);
                float radius=kind==0u?0:0.5f*length(hi-lo);
                float len=length(axis);
                // Conservative support of the position sphere and normal box.
                // Rounding must never turn a tangent into a false rejection.
                float slack=1e-5f*(1+len+length(a.xyz)+radius);
                float3 upper=max(ti_box(base+6)*axis,ti_box(base+9)*axis);
                bool reject=dot(upper,1.0f.xxx)+1.002f*radius < -slack;
                if(kind==2u && dot(-axis,b.xyz)+radius+slack < b.w*max(0,len-radius))
                    reject=true;
                if(!reject)InterlockedOr(ti_masks[z*2u+word],bit);
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    return uint2(ti_masks[slice*2],ti_masks[slice*2+1]);
}
#endif

#if TI_PUNCTUAL
// Shade the existing first-hit material. A blocked or black connection
// cannot spawn a second shadow query in the stochastic emitter estimator.
float3 ti_punctual(uint2 mask,TiHit hit,float3 view,TiLobes l,float4 m[16],bool transmit,out float3 diffuse){
    float3 sum=0;
    diffuse=0;
#if TI_SINGLE_SUN
    // No loop-carried material or shadow state for a one-bit mask.
    if(any(mask)){
#else
    [loop]while(any(mask)){
#endif
        uint word=mask.x==0?1u:0u;
        uint key=32u*word+firstbitlow(mask[word]);
        mask[word]&=mask[word]-1u;
        uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
        TiConnection c=(TiConnection)0;
        c.ray=ti_light_ray(key,kind,hit.position,0);
        float3 d=c.ray.direction;
        if(c.ray.distance_to_light<=0 || c.ray.cone<=0 || (!transmit && dot(hit.normal,d)<=0)){
#if TI_SINGLE_SUN
            return 0;
#else
            continue;
#endif
        }
        c.id=uint(TI_LOAD(emitters,ti_emitter_at(key,4)).x);
        c.weight=1;
        float3 matte;
        float3 li=ti_incident(c,0,(TiVolume)0);
        float3 lit=li*ti_response(m,l,hit.normal,view,d,false,matte);
        if(any(lit>0)){
            float visibility=ti_light_visibility(hit.position,uint2(hit.obj,hit.prim),c.ray);
            sum+=lit*visibility;
            diffuse+=li*matte*visibility;
        }
    }
    return sum;
}
#endif
