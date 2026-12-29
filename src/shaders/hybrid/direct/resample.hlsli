
// Independent ReSTIR DI estimator [H6]. Stored weights are in the same
// (emitter, square) measure for every receiver. Never store visibility
// or a denoised pixel in the reservoir.
struct Reservoir {
    SampleH selected;
    float target;
    float sum;
    float count;
};
void stream_draw(inout Reservoir a,SampleH s,float target,float inv,float multiplicity,float xi){
    a.count+=multiplicity;
    float w=target*inv*multiplicity;
    if(w<=0 || !isfinite(w))return;
    a.sum+=w;
    if(xi*a.sum<w){
        a.selected=s;
        a.target=target;
    }
}
float estimate_weight(Reservoir a){
    return a.target>0 && a.count>0?a.sum/(a.target*a.count):0;
}
bool compatible(SurfaceH s,SurfaceH v,float footprint){
    // The normal cone of a specular lobe shrinks with roughness.
    float deviation=clamp(max(s.rough,v.rough)*footprint,1.e-4,.1);
    return v.depth>0 && dot(s.n,v.n)>=cos(deviation) &&
        abs(s.rough-v.rough)<=.05 && abs(s.metal-v.metal)<=.05 &&
        abs(s.glass-v.glass)<=.05;
}
bool reprojectable(Patch s,uint2 p,float2 motion,out int2 prior){
    prior=int2(floor(float2(p)+.5+motion));
    float4 clip=project_h(float4(s.x,1),16u);
    return inside_view(prior)&&clip.w>0;
}
void reuse_draw(inout Reservoir a,Patch s,float4 value,float m,float xi){
    if(value.x<1 || value.x>float(LAMPS.x)||m<=0)return;
    SampleH sample=make_sample(uint(value.x)-1u,value.yz);
    Incident v=connection(s,sample,false);
    stream_draw(a,sample,sample_target(v,s),value.w,m,xi);
}

#if STAGE_initialize
void write_g(uint2 p,SurfaceH m,uint2 ids){
    uint q=uint(round(m.metal*4095))|(uint(round(m.glass*4095))<<12u);
    uint f=uint(round(m.back*65535))|(m.flags<<16u);
    dst[tile_pos(p,0)]=float4(m.n,m.depth);
    dst[tile_pos(p,1)]=float4(m.albedo,m.rough);
    dst[tile_pos(p,2)]=float4(m.emit,float(q));
    dst[tile_pos(p,3)]=float4(m.spec,m.ior);
    dst[tile_pos(p,4)]=float4(m.back_color,float(f));
#if EXTENDED_IDS
    dst[tile_pos(p,5)]=float4(ids,0,0);
#endif
}
void initialize(uint2 p){
    SurfaceH material=(SurfaceH)0;
    uint2 identity=0;
    Reservoir reservoir=(Reservoir)0;
    float old_count=0;
    if(position_h(p).w!=0){
        TiHit hit=primary_hit(p);
        float3 v=toward_eye(hit.position);
        Boundary boundary;
        Patch s=decode_hit(hit,v,ti_camera_cone(hit.position).x,true,boundary);
        material=s.m;
        identity=uint2(hit.obj,boundary.material);
        if(LAMPS.x>LAMPS.y && (s.m.flags&SURFACE_FLAT)==0){
            uint n=DIRECT_CFG.x;
            uint first=FRAME_NO*n;
            uint key=dimension_seed(p,7u);
            [loop] for(uint j=0;j<n;j++){
                float inv;
                SampleH trial=choose_light(p,2u,first+j,inv);
                float pdf=sample_target(connection(s,trial,false),s);
                stream_draw(reservoir,trial,pdf,inv,1,uniform_h(key+first+j));
            }
#if HISTORY
            int2 previous;
            if(reprojectable(s,p,displacement_h(p),previous)){
                SurfaceH v0=load_surface(old_g,previous);
                float4 old_clip=project_h(float4(s.x,1),16u);
                if(compatible(s.m,v0,.125) &&
                   abs(v0.depth-old_clip.w)<max(pixel_width(v0.depth)*2,.01*v0.depth)){
                    float4 meta=TI_LOAD(prior_di,previous+int2(0,SIZE.y));
                    old_count=min(meta.x,float(DIRECT_CFG.y*n));
                    reuse_draw(reservoir,s,TI_LOAD(prior_di,previous),old_count,uniform_h(key+first-1u));
                }
            }
#endif
        }
    }else{
#if DAYLIGHT_PRIMARY
        material.emit=sky_color_from(daylight_background,camera_dir(p));
#else
        material.emit=sky_color(camera_dir(p));
#endif
    }
    write_g(p,material,identity);
    SampleH sample=reservoir.selected;
    feedback_out[p]=float4(reservoir.target>0?float(sample.light+1u):0,sample.uv,estimate_weight(reservoir));
    feedback_out[p+uint2(0,SIZE.y)]=float4(reservoir.count,reservoir.target,old_count,0);
}
#endif

#if STAGE_shade_lights
Reservoir merge_neighbors(uint2 p,Patch s,out float3 diagnostic){
    Reservoir result=(Reservoir)0;
    float4 current=TI_LOAD(fresh_di,p);
    float4 stats=TI_LOAD(fresh_di,p+uint2(0,SIZE.y));
    result.selected=make_sample(max(1u,uint(current.x))-1u,current.yz);
    result.target=stats.y;
    result.sum=current.w*result.target*stats.x;
    result.count=stats.x;
    float before=result.count;
#if NEIGHBORS
    uint count=DIRECT_CFG.z;
    float2 phase=sample_square(p,9u,FRAME_NO);
    [loop] for(uint i=0;i<count;i++){
        float angle=frac(phase.x+.61803398875*i);
        float radius=asfloat(DIRECT_CFG.w)*sqrt((i+phase.y)/count);
        int2 q=int2(p)+int2(round(azimuth(angle)*radius));
        if(!inside_view(q)||all(q==int2(p)))continue;
        SurfaceH other=surface_h(q);
        if(!compatible(s.m,other,.25))continue;
        float3 separation=position_h(q).xyz-s.x;
        if(abs(dot(separation,s.ng))>pixel_width(s.m.depth)*(1+radius*.05))continue;
        float m=TI_LOAD(fresh_di,q+int2(0,SIZE.y)).x;
        reuse_draw(result,s,TI_LOAD(fresh_di,q),m,uniform_h(dimension_seed(p,11u)+16*FRAME_NO+i));
    }
#endif
    diagnostic=float3(stats.z,max(0,result.count-before),result.count)/max(1,result.count);
    return result;
}
void shade_lights(uint2 p){
    Patch s=from_screen(p);
    float3 direct=0,gloss=0;
    float len=0;
    float visibility=1,blocker=0;
    float3 sunlit=0;
    if(s.m.depth>0 && (s.m.flags&SURFACE_FLAT)==0){
        // Only this light's visibility is a single scalar. All other
        // emitters keep their own RGB contribution and visibility.
        if(KEY_COLOR.w!=0){
            Incident k=key_connection(s,sample_square(p,1u,FRAME_NO));
            sunlit=sum_incident(s,k);
            ShadowSegment ray;
            float3 shadow_filter=visibility_rgb(s,k,ray);
            visibility=max(shadow_filter.x,max(shadow_filter.y,shadow_filter.z));
            if(visibility>0)sunlit*=shadow_filter/visibility;
            if(visibility<1&&(KEY_AXIS.w>0||VIEW_ID==8u)){
                blocker=blocker_distance(s,ray,0);
            }
        }
        [loop] for(uint i=0;i<LAMPS.y;i++){
            Incident d=connection(s,make_sample(i,.5),false);
            float3 visible=visibility_rgb(s,d);
            direct+=d.irradiance*visible;
            gloss+=d.glossy*visible;
        }
        if(LAMPS.x>LAMPS.y){
            float3 reuse;
            Reservoir r=merge_neighbors(p,s,reuse);
            if(r.target>0){
                Incident c=connection(s,r.selected,false);
                ShadowSegment ray;
                float3 v=visibility_rgb(s,c,ray);
                float3 scale=estimate_weight(r)*v;
                direct+=c.irradiance*scale;
                gloss+=c.glossy*scale;
                len=c.distance;
                if(!any(v>0))len=blocker_distance(s,ray,len);
            }
            if(VIEW_ID==10u)direct=reuse;
        }
    }
    dst[p]=float4(sane(direct),min(len,65504.));
    secondary_out[p]=float4(sane(gloss),1);
    moments_out[p]=float4(sane(sunlit),visibility);
    moments_out[p+uint2(0,SIZE.y)]=float4(blocker,0,0,0);
}
#endif
