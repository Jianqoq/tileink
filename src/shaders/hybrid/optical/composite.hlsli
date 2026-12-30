// Demodulation is symmetric about the specular filter. Beauty shares the
// existing REBLUR pass for eligible closed dielectric signals (H35).
#if EXTERNAL
// D105. The beauty signal can share an existing REBLUR pass for the two
// rough dielectric lobes. Separate views retain their independent signals.
bool filter_glass_h(SurfaceH m,float distance){
    return VIEW_ID==0u&&in_nrd_range(m)&&optical_lobe(m)&&m.glass>0&&
        (m.rough>0||distance>=DIFFUSE_TRANSMISSION_OFFSET)&&
        (m.flags&(SURFACE_SHEET|SURFACE_OPEN))==0u;
}
#if REFRACTION_PSR
float4 refraction_guide_h(uint2 p){
    return TI_LOAD(optical_psr,p+uint2(0,SIZE.y));
}
float3 refraction_normal_h(float packed){
    uint code=uint(packed<0?-packed-1:packed);
    float2 oct=float2(code&4095u,code>>12u)*(2./4095.)-1;
    float3 n=float3(oct,1-dot(1,abs(oct)));
    if(n.z<0)n.xy=(1-abs(n.yx))*lerp(-1,1,step(0,n.xy));
    return normalize(n);
}
#endif
float diffuse_guide_h(float tag){
    if(tag<float(STRATIFIED_TRANSMISSION_BIT))return float(tag>=DIFFUSE_TRANSMISSION_OFFSET);
    return float((uint(tag)>>15u)&255u)/255.;
}
float transmission_distance_h(float tag){
    if(tag>=float(STRATIFIED_TRANSMISSION_BIT))return f16tof32(uint(tag)&32767u);
    return tag>=DIFFUSE_TRANSMISSION_OFFSET?tag-DIFFUSE_TRANSMISSION_OFFSET:tag;
}
float3 optical_response_h(SurfaceH m,uint2 p,bool include_reflection,float diffuse_fraction,out float roughness,float internal_reflection=0){
    float nv=saturate(dot(m.n,toward_eye(position_h(p).xyz)));
    float eta=rcp(max(1,m.ior));
    float ct=sqrt(saturate(1-(1-nv*nv)*eta*eta));
    float f=transmitted_h(nv,eta);
    float3 r=mirror_tint(m,nv);
    float3 t=m.albedo*((1-m.metal)*m.glass*(1-f));
    if(m.rough==0){
        // The smooth interface redirects a broad Lambertian signal.
        roughness=1;
        return max(1.e-4,t+(include_reflection?r:0));
    }
    // Ratio of refracted to reflected solid angle at the macro normal.
    float span=ct-eta*nv;
    float j=min(1,span*span/max(1.e-8,4*nv*ct));
    float r_weight=ti_luma(r),t_weight=ti_luma(t);
    // D106/H58. Subpixel diffuse receivers retain their wider guide.
    float peak=j*(r_weight+t_weight)/max(1.e-8,j*r_weight+t_weight);
    float area=max(1.e-8,lerp(peak,1,diffuse_fraction));
    // H59. Mixture densities add in solid angle. Estimate the equivalent
    // aperture from their weighted peak density, rather than letting a
    // small reflected tail enlarge the main transmitted image.
    area/=(1-internal_reflection)+internal_reflection*area;
    roughness=m.rough*pow(area,.25);
    return max(1.e-4,r+t);
}
#endif
#if STAGE_prepare_reflections
float3 reconstruct_h(uint2 p,SurfaceH m,float4 original){
    if(FILTERS.y==0||!optical_lobe(m)||m.depth<=0||m.rough<=0||original.w<0)return original.rgb;
    float4 a=asfloat(TI_RAW(35));
    float4 b=asfloat(TI_RAW(36));
    int radius=int(a.x);
    float width=max(b.x,b.y*m.rough);
    float step=max(1.e-6,pixel_width(m.depth)*b.z);
    float3 x=position_h(p).xyz;
    float3 sum=0;
    float weight=0;
    [loop]for(int i=-radius;i<=radius;i++){
        [loop]for(int j=-radius;j<=radius;j++){
            int2 q=int2(p)+int2(i,j);
            if(!inside_view(q))continue;
            float4 data=TI_LOAD(reflected,q);
            if(data.w<=0)continue;
            SurfaceH sample_m=surface_h(q);
            float c=saturate(dot(m.n,sample_m.n));
            if(c<a.y||abs(m.rough-sample_m.rough)>a.z||abs(m.metal-sample_m.metal)>a.w)continue;
            float h=dot(position_h(q).xyz-x,geom_h(p))/step;
            float w=exp(-.5*((i*i+j*j)/(width*width)+h*h))*pow(c,b.w);
            sum+=w*data.rgb/glossy_weight(sample_m);
            weight+=w;
        }
    }
    return weight>0?glossy_weight(m)*(sum/weight):original.rgb;
}
#if OPTICAL_SHADOW_MOTION
float refraction_confidence_h(uint2 p,float4 guide,float initial){
    float c=initial;
    if(c==0)return c;
    float3 n=refraction_normal_h(guide.w);
    float extent=max(2*pixel_width(guide.z),.01*guide.z);
    [unroll]for(int y=-1;y<=1;++y){
        [unroll]for(int x=-1;x<=1;++x){
            uint2 q=uint2(clamp(int2(p)+int2(x,y),0,int2(SIZE)-1));
            float4 other=refraction_guide_h(q);
            if(other.z>0&&abs(other.z-guide.z)<=extent&&
               (other.w<0)==(guide.w<0)&&dot(n,refraction_normal_h(other.w))>.9){
                c=min(c,TI_LOAD(transmitted,q).w);
            }
        }
    }
    return c;
}
#endif
#if EXTERNAL && REFRACTION_PSR && !PRISM
// H70. Fill only intentionally untraced rough pixels. Supply the sole
// REBLUR pass with compatible radiance and hit-distance observations.
float4 rough_support_h(uint2 p,SurfaceH m){
    if(VIEW_ID!=0u||m.glass>0||m.depth<=0||m.rough<=0||!optical_lobe(m))return 0;
    float4 limits=asfloat(TI_RAW(35));
    float3 origin=position_h(p).xyz;
    float3 normal=geom_h(p);
    float object_id=receiver(p,1u).x;
    float band=pixel_width(m.depth);
    float4 sum=0;
    float normalization=0;
    [unroll]for(int y=-1;y<=1;++y){
        [unroll]for(int x=-1;x<=1;++x){
            int2 q=int2(p)+int2(x,y);
            if(!inside_view(q))continue;
            float4 sample_value=TI_LOAD(reflected,q);
            if(sample_value.w<=0||receiver(q,1u).x!=object_id)continue;
            SurfaceH sample_surface=surface_h(q);
            if(sample_surface.glass>0||sample_surface.rough<=0||
               abs(sample_surface.rough-m.rough)>limits.z||
               abs(sample_surface.metal-m.metal)>limits.w)continue;
            float cosine=dot(sample_surface.n,m.n);
            if(cosine<limits.y)continue;
            float height=abs(dot(position_h(q).xyz-origin,normal));
            if(height>band)continue;
            float weight=cosine*rcp(1+x*x+y*y);
            sum+=weight*float4(sample_value.rgb/glossy_weight(sample_surface),sample_value.w);
            normalization+=weight;
        }
    }
    if(normalization==0)return 0;
    sum/=normalization;
    sum.rgb*=glossy_weight(m);
    return sum;
}
#endif
void prepare_reflections(uint2 p){
    SurfaceH m=surface_h(p);
    float4 data=TI_LOAD(reflected,p);
#if EXTERNAL
    float3 response=glossy_weight(m);
#if REFRACTION_PSR && !PRISM
    if(data.w==ROUGH_REFLECTION_NOT_TRACED&&m.rough>0&&m.glass==0)
        data=rough_support_h(p,m);
#endif
    float4 through=TI_LOAD(transmitted,p);
#if HAVE_CONFIDENCE_OUT
    hy_confidence_out[p]=1;
#endif
#if REFRACTION_PSR
#if PRISM
    float4 partition=TI_LOAD(optical_psr,p);
#endif
    float4 guide=refraction_guide_h(p);
    if(guide.z>0){
        bool mirror=planar_mirror_h(m);
        float roughness=1;
        if(!mirror)response=optical_response_h(m,p,false,1,roughness);
        float4 stochastic=TI_LOAD(optical_psr,p);
        m.depth=guide.z;
        m.n=refraction_normal_h(guide.w);
        m.rough=roughness;
        m.glass=0;
#if OPTICAL_SHADOW_MOTION
        float confidence=mirror?data.w:refraction_confidence_h(p,guide,through.w);
#if HAVE_CONFIDENCE_OUT
        hy_confidence_out[p]=confidence;
#else
        // Older NRD bridges can reject unsafe history through their MV input.
        if(confidence==0)guide.xy=2;
#endif
#endif
        guides_h(p,m,guide.xy,mirror?1u:guide.w<0?3u:0u);
        hy_signal_out[p]=reblur_signal(stochastic.rgb/response,stochastic.w,m.depth,m.rough);
        return;
    }
#endif
    if(filter_glass_h(m,through.w)
#if REFRACTION_PSR && PRISM
        &&partition.w!=UNFILTERED_SPECTRAL_TRANSMISSION
#endif
    ){
        bool include_reflection=data.w>=0;
        float t=transmission_distance_h(abs(through.w));
        float diffuse_support=diffuse_guide_h(through.w);
        // H58. Once the camera-side refraction spans multiple pixels, the
        // Snell-mapped lobe controls reconstruction. Diffuse scattering at
        // the receiver does not widen that lobe (Walter et al., 2007).
        float refraction_span=m.rough*m.rough*abs(1-rcp(max(1,m.ior)))*t;
        float pixels=refraction_span/max(1.e-8,pixel_width(m.depth+t));
        float diffuse_guide=diffuse_support*(1-saturate(pixels-1));
        float reflected_fraction=0;
#if REFRACTION_PSR && !PRISM
        float4 partition=TI_LOAD(optical_psr,p);
        reflected_fraction=saturate(LENS_EMISSION_PARTITION-partition.w);
#endif
        float roughness;
        response=optical_response_h(m,p,include_reflection,diffuse_guide,roughness,reflected_fraction);
        m.rough=roughness;
        float3 noisy=through.rgb;
#if REFRACTION_PSR
        if(partition.w<0)noisy=partition.rgb;
#endif
        data.rgb=(include_reflection?data.rgb:0)+noisy;
        float r=include_reflection?abs(data.w):0;
        data.w=r<=0?t:t<=0?r:min(r,t);
    }
    guides_h(p,m);
    hy_signal_out[p]=reblur_signal(data.rgb/response,abs(data.w),m.depth,m.rough);
#else
    dst[p]=float4(reconstruct_h(p,m,data),1);
#endif
}
#endif
#if STAGE_combine_layers
#if CAUSTIC_REFLECTION
// H48. Follow the already traced first mirror segment to its receiver.
// The photon grid is irradiance before material, so its diffuse term can
// be evaluated for this ray from the same visible surface.
float3 reflected_caustic_h(uint2 p,SurfaceH m,float distance){
    distance=abs(distance);
    if(m.rough!=0||m.glass<=0||(m.flags&SURFACE_FRONT)==0u||
       distance<=0||distance>=65504.)return 0;
    float3 origin=position_h(p).xyz;
    float3 view=toward_eye(origin);
    float3 direction=reflect(-view,m.n);
    float3 hit=origin+distance*direction;
    float4 clip=project_h(float4(hit,1),12u);
    if(clip.w<=0)return 0;
    float2 sample_position=raster_h(clip)-.5;
    if(any(sample_position<0)||any(sample_position>=float2(SIZE)-1))return 0;
    int2 start=int2(floor(sample_position));
    float2 f=frac(sample_position);
    float tolerance=.5*pixel_width(depth_at(hit));
    float3 irradiance=0;
    [unroll]for(int y=0;y<=1;++y){
        [unroll]for(int x=0;x<=1;++x){
            uint2 q=uint2(start+int2(x,y));
            float4 position=position_h(q);
            float3 normal=geom_h(q);
            if(position.w==0||dot(normal,direction)>=0||
               abs(dot(normal,position.xyz-hit))>tolerance)continue;
            SurfaceH receiver=surface_h(q);
            if((receiver.flags&SURFACE_BEAM_RECEIVER)==0u)continue;
            float2 w=lerp(1-f,f,float2(x,y));
            float3 photons=asfloat(photon_grid.Load3(12u*pixel_index(q)));
            irradiance+=w.x*w.y*diffuse_h(receiver,-direction)*photons;
        }
    }
    return mirror_tint(m,saturate(dot(m.n,view)))*irradiance;
}
#endif
#if EXTERNAL
#if REFRACTION_PSR
float3 optical_receiver_point_h(uint2 p,float view_depth){
    float3 lens=position_h(p).xyz;
    float3 path=-toward_eye(lens);
    float slope=abs(dot(asfloat(TI_RAW(20u)).xyz,path));
    return lens+path*((view_depth-depth_at(lens))/max(slope,1.e-8));
}
// H53. Resolve one pixel footprint on the virtual receiver plane. Samples
// across the water boundary or on a different receiver plane are rejected.
float3 resolve_refracted_diffuse_h(uint2 p,float4 guide,float3 center){
    float3 origin=optical_receiver_point_h(p,guide.z);
    float3 normal=refraction_normal_h(guide.w);
    float footprint=max(pixel_width(guide.z),1.e-8);
    float3 sum=4*center;
    float total=4;
    float energy=ti_luma(center);
    [unroll]for(int y=-1;y<=1;++y){
        [unroll]for(int x=-1;x<=1;++x){
            if(x==0&&y==0)continue;
            int2 q=int2(p)+int2(x,y);
            if(!inside_view(q))continue;
            float4 other=refraction_guide_h(uint2(q));
            if(other.z<=0||(guide.w<0)!=(other.w<0))continue;
            float3 delta=optical_receiver_point_h(uint2(q),other.z)-origin;
            float plane_weight=1-saturate(abs(dot(normal,delta))/footprint);
            float agreement=saturate(dot(normal,refraction_normal_h(other.w)));
            float3 sample=unpack_reblur(TI_LOAD(hy_filtered,q));
            float other_energy=ti_luma(sample);
            float ratio=min(energy,other_energy)/max(max(energy,other_energy),1.e-8);
            float w=float((2-abs(x))*(2-abs(y)))*plane_weight*agreement*ratio;
            sum+=w*sample;
            total+=w;
        }
    }
    return sum/total;
}
#endif
#if REFRACTION_PSR
float3 resolve_lens_emission_h(uint2 p,SurfaceH lens,float4 through){
    float3 origin=position_h(p).xyz;
    float3 normal=geom_h(p);
    float extent=max(1.e-8,pixel_width(lens.depth));
    // The radius is measured in pixels at the first hit inside the
    // refracted GGX lobe. Twice its slope scale covers 80% of the
    // normal-incidence slope distribution (Walter et al., 2007).
    float distance=transmission_distance_h(through.w);
    float slope=lens.rough*lens.rough*abs(1-rcp(max(1,lens.ior)));
    float projected=distance*slope/max(1.e-8,pixel_width(lens.depth+distance));
    int radius=clamp(int(ceil(2*projected)),1,4);
    float3 sum=through.rgb;
    float total=1;
    [loop]for(int y=-radius;y<=radius;++y){
        [loop]for(int x=-radius;x<=radius;++x){
            if(x==0&&y==0)continue;
            int2 q=int2(p)+int2(x,y);
            if(!inside_view(q)||TI_LOAD(optical_psr,q).w>LENS_EMISSION_PARTITION)continue;
            float3 delta=position_h(q).xyz-origin;
            float agree=saturate(dot(normal,geom_h(q)));
            float plane=1-saturate(abs(dot(normal,delta))/extent);
            float2 footprint=1-abs(float2(x,y))/float(radius+1);
            float w=plane*agree*footprint.x*footprint.y;
            sum+=w*TI_LOAD(transmitted,q).rgb;
            total+=w;
        }
    }
    return sum/total;
}
#endif
// H51. A small spatial filter of the demodulated diffuse return.
// Reuse the stratification depth and diffuse support. The radiance
// ratio also limits cross-talk at unresolved receiver boundaries.
float3 diffuse_transmission_sample_h(uint2 p,SurfaceH front,float4 reflection,float4 through){
    float3 center=unpack_reblur(TI_LOAD(hy_filtered,p));
    if(front.rough==0||reflection.w<HALF_H||TI_RAW(42u).w==0||
       through.w<float(STRATIFIED_TRANSMISSION_BIT))return center;
    float support=diffuse_guide_h(through.w);
    float distance=transmission_distance_h(through.w);
    if(support==0||distance<=0)return center;
    float pixel=max(1.e-7,pixel_width(front.depth+distance));
    float3 sum=4*center;
    float weight=4;
    [unroll]for(int y=-1;y<=1;++y){
        [unroll]for(int x=-1;x<=1;++x){
            if(x==0&&y==0)continue;
            int2 q=int2(p)+int2(x,y);
            if(!inside_view(q))continue;
            float4 neighbor=TI_LOAD(transmitted,q);
            if(neighbor.w<float(STRATIFIED_TRANSMISSION_BIT)||TI_LOAD(reflected,q).w<HALF_H)continue;
            float other_distance=transmission_distance_h(neighbor.w);
            float span=pixel*(2+abs(x)+abs(y));
            float w=1-saturate(abs(distance-other_distance)/span);
            w*=diffuse_guide_h(neighbor.w)*(3-abs(x)-abs(y));
            float3 value=unpack_reblur(TI_LOAD(hy_filtered,q));
            float3 ratio=min(center,value)/max(1.e-8,max(center,value));
            w*=max(ratio.x,max(ratio.y,ratio.z));
            sum+=w*value;
            weight+=w;
        }
    }
    return lerp(center,sum/weight,support);
}
#endif
void combine_layers(uint2 p){
    SurfaceH m=surface_h(p);
    float4 raw=TI_LOAD(reflected,p);
    float3 r=raw.rgb;
    float4 through=TI_LOAD(transmitted,p);
    float3 t=through.rgb;
#if REFRACTION_PSR
    float4 fallback=TI_LOAD(optical_psr,p);
#endif
    if(VIEW_ID!=15u){
#if EXTERNAL
#if REFRACTION_PSR
        if(refraction_guide_h(p).z>0){
            if(planar_mirror_h(m)){
                if(fallback.w>0)r+=unpack_reblur(TI_LOAD(hy_filtered,p))*glossy_weight(m);
            }else{
                float unused;
                float3 optical=unpack_reblur(TI_LOAD(hy_filtered,p));
                if(m.rough>0)optical=resolve_refracted_diffuse_h(p,refraction_guide_h(p),optical);
                t+=optical*optical_response_h(m,p,false,1,unused);
            }
        }else
#endif
        if(filter_glass_h(m,through.w)
#if REFRACTION_PSR && PRISM
            &&fallback.w!=UNFILTERED_SPECTRAL_TRANSMISSION
#endif
        ){
            float unused;
            bool include_reflection=raw.w>=0;
            float3 exact=0;
#if REFRACTION_PSR
            if(fallback.w<=LENS_EMISSION_PARTITION)exact=resolve_lens_emission_h(p,m,through);
            else if(fallback.w<0)exact=t;
#endif
            t=exact+diffuse_transmission_sample_h(p,m,raw,through)*
                optical_response_h(m,p,include_reflection,diffuse_guide_h(through.w),unused);
            if(include_reflection)r=0;
        }else{
#if REFRACTION_PSR
            if(fallback.w<0)t+=fallback.rgb;
#endif
            bool estimated_rough=false;
#if REFRACTION_PSR && !PRISM
            estimated_rough=raw.w==ROUGH_REFLECTION_NOT_TRACED&&m.rough>0&&m.glass==0;
#endif
            if(in_nrd_range(m)&&optical_lobe(m)&&(raw.w>=0||estimated_rough)){
                r=unpack_reblur(TI_LOAD(hy_filtered,p))*glossy_weight(m);
            }
        }
#else
        r=TI_LOAD(resolved,p).rgb;
#endif
    }
#if CAUSTIC_REFLECTION
    if(VIEW_ID==0u)r+=reflected_caustic_h(p,m,raw.w);
#endif
    float3 c=TI_LOAD(base,p).rgb;
    if(VIEW_ID==0u)c+=r+t;
    if(VIEW_ID==14u||VIEW_ID==15u)c=r;
    if(VIEW_ID==16u)c=t;
    dst[p]=float4(sane(c),1);
}
#endif
