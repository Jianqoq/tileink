// H43–H45. Light-side estimator for mesh light transmission and TIR caustics.
// The screen buffer stores incoming irradiance divided by pi, before material.
void clear_caustic(uint2 pixel){
    photon_grid.Store3(12u*pixel_index(pixel),0u);
}

#if STAGE_plan_caustic || STAGE_prefix_caustic || STAGE_trace_caustic
static const uint guide_size_h=CAUSTIC_GUIDE_SIDE*CAUSTIC_GUIDE_SIDE;
static const uint guide_trials_h=8u;
uint guide_base_h(uint family){return 12u*SIZE.x*SIZE.y+8u*guide_size_h*family;}
uint guide_prefix_h(uint family,uint bin){return photon_grid.Load(guide_base_h(family)+4u*(guide_size_h+bin));}
#endif

#if STAGE_prefix_caustic
void prefix_caustic(uint2 pixel){
    uint base=guide_base_h(pixel.x);
    uint prefix=0;
    [loop]for(uint i=0;i<guide_size_h;++i){
        uint x=i%CAUSTIC_GUIDE_SIDE, y=i/CAUSTIC_GUIDE_SIDE;
        uint score=0;
        // Smooth the noisy pilot counts over one angular cell. Azimuth
        // wraps around the cone; the radial coordinate has open ends.
        [unroll]for(int j=-1;j<=1;++j){
            [unroll]for(int k=-1;k<=1;++k){
                uint u=uint(clamp(int(x)+k,0,int(CAUSTIC_GUIDE_SIDE)-1));
                uint v=(y+CAUSTIC_GUIDE_SIDE+uint(j))%CAUSTIC_GUIDE_SIDE;
                score+=photon_grid.Load(base+4u*(u+v*CAUSTIC_GUIDE_SIDE));
            }
        }
        prefix+=score;
        photon_grid.Store(base+4u*(guide_size_h+i),prefix);
    }
}
#endif

#if STAGE_plan_caustic || STAGE_trace_caustic
#define CAUSTIC_OBSERVER settings.layout_info.x
#define CAUSTIC_RGB ((settings.layout_info.y&1u)!=0u)
#define CAUSTIC_CLEAR ((settings.layout_info.y&4u)!=0u)
#define CAUSTIC_SEPARATE_POINT_GUIDE ((settings.layout_info.y&8u)!=0u)

struct BeamSpectrum {
    uint band;
    float cauchy;
    float3 response;
};
static const uint wavelength_band_h=3u;
static const uint clear_band_h=4u;

BeamSpectrum clear_beam_h(){
    BeamSpectrum result=(BeamSpectrum)0;
    result.band=clear_band_h;
    result.response=1;
    return result;
}

BeamSpectrum rgb_beam_h(uint band){
    BeamSpectrum result=(BeamSpectrum)0;
    result.band=band;
    result.response[band]=1;
    return result;
}

// H44. The observer table stores D65-weighted, signed linear RGB times
// the interval measure. Invert its CDF and interpolate inside the bin.
BeamSpectrum wavelength_beam_h(float u){
    uint lo=0u,hi=CAUSTIC_OBSERVER_KNOTS-1u;
    [loop]while(hi-lo>1u){
        uint mid=(lo+hi)/2u;
        if(u<asfloat(TI_RAW(CAUSTIC_OBSERVER+mid).w))hi=mid;
        else lo=mid;
    }
    float4 a=asfloat(TI_RAW(CAUSTIC_OBSERVER+lo));
    float4 b=asfloat(TI_RAW(CAUSTIC_OBSERVER+hi));
    float mass=b.w-a.w;
    float f=saturate((u-a.w)/mass);
    float nm=360.+5.*(float(lo)+f);
    const float d=587.6,F=486.1,C=656.3;
    BeamSpectrum result;
    result.band=wavelength_band_h;
    result.cauchy=(rcp(nm*nm)-rcp(d*d))/(rcp(F*F)-rcp(C*C));
    result.response=lerp(a.xyz,b.xyz,f)/mass;
    return result;
}

uint mesh_prefix_h(uint key){
    if(key==0)return 0;
    uint tail=key-1u, page=tail/1024u;
    uint prefix=page==0?0:uint(TI_LOAD(light_distribution,uint2(page-1u,1u)).w);
    return prefix+uint(TI_LOAD(light_distribution,ti_power_at(tail)).w);
}

float4 photon_cone_h(float3 origin){
    if(settings.features.w==0)return 0;
    float4 target=asfloat(TI_RAW(settings.features.w));
    float3 offset=target.xyz-origin;
    float distance2=dot(offset,offset);
    float radius2=target.w*target.w;
    if(distance2<=radius2)return 0;
    float sin2=radius2/distance2;
    if(sin2<1.e-6)return 0;
    return float4(offset*rsqrt(distance2),sin2/(1+sqrt(1-sin2)));
}

float3 cone_direction_h(float4 cone,float2 square){
    float z=1-square.x*cone.w;
    return around_h(cone.xyz,float3(azimuth(square.y)*sqrt(max(0,1-z*z)),z));
}

bool photon_emitter_h(uint seed,uint family,out PathH path,out float3 power,out float3 normal,out float inverse_mass){
    path=new_path();
    power=0;
    normal=0;
    inverse_mass=0;
    uint first_key=CAUSTIC_CLEAR?0u:LAMPS.z,last_key=settings.features.z;
    if(CAUSTIC_SEPARATE_POINT_GUIDE&&family<2u){
        if(family==0u)first_key=LAMPS.z;
        else last_key=LAMPS.z;
    }
    uint first=mesh_prefix_h(first_key);
    uint last=mesh_prefix_h(last_key);
    if(last<=first)return false;
    uint mass=last-first;
    uint ticket=first+min(mass-1u,uint(uniform_h(seed)*float(mass)));
    uint key=ti_static_find_ticket(light_distribution,LAMPS.x,ticket);
    inverse_mass=float(mass)/TI_LOAD(light_distribution,ti_power_at(key)).z;
    float4 source=TI_LOAD(emitters,ti_emitter_at(key,0));
    // H48. A delta point stores radiant intensity and has no area,
    // emission normal, or endpoint triangle.
    if(CAUSTIC_CLEAR&&source.w==1&&TI_LOAD(emitters,ti_emitter_at(key,3)).x==0){
        path.org=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz;
        path.surface=~0u;
        power=source.rgb;
        return any(power>0);
    }
    if(source.w!=4 && source.w!=5)return false;
    float3 edge_u=TI_LOAD(emitters,ti_emitter_at(key,2)).xyz;
    float3 edge_v=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
    float3 cross_edges=cross(edge_u,edge_v);
    float area2=length(cross_edges);
    if(area2<=0)return false;
    normal=cross_edges/area2;
    if(source.w==5 && uniform_h(seed+1u)<.5)normal=-normal;
    float2 uv=sqrt(uniform_h(seed+2u))*float2(1-uniform_h(seed+3u),uniform_h(seed+3u));
    TiEmitterRay light=(TiEmitterRay)0;
    light.emission=source.rgb;
    ti_mesh_endpoint(key,uv,light);
    if(!any(light.emission>0))return false;
    path.org=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz+(uv.x-1./3.)*edge_u+(uv.y-1./3.)*edge_v;
    path.surface=light.endpoint;
    power=light.emission*(area2*(source.w==5?1:.5));
    return true;
}

#if STAGE_trace_caustic
float3 photon_direction_h(float3 origin,float3 normal,float2 square,uint seed,out float density,out float acceptance){
    float4 cone=photon_cone_h(origin);
    bool point_source=all(normal==0);
    float z=1-2*square.x;
    float3 direction=point_source?float3(azimuth(square.y)*sqrt(max(0,1-z*z)),z):cosine_h(square,normal);
    density=(point_source?.25:max(0,dot(direction,normal)))/PI_H;
    acceptance=1;
    if(cone.w==0)return direction;
    // The pilot is a proposal, with independent random draws in this pass.
    // A uniform cone and the cosine tail cover unseen directions and bands.
    const float guide_mass=.875;
    // H48. Fit the angular distribution separately for area and point
    // emitters so the success of one family does not drive the other's PDF.
    uint family=uint(CAUSTIC_SEPARATE_POINT_GUIDE&&point_source);
    uint total=guide_prefix_h(family,guide_size_h-1u);
    float learned_mass=total>0?.75:0;
    bool guided=uniform_h(seed+6u)<guide_mass;
    float2 uv=square;
    if(guided){
        if(uniform_h(seed+7u)<learned_mass){
            uint ticket=min(total-1u,uint(uniform_h(seed+8u)*total));
            uint lo=0,hi=guide_size_h-1u;
            [loop]while(lo<hi){
                uint mid=(lo+hi)/2u;
                if(ticket<guide_prefix_h(family,mid))hi=mid;
                else lo=mid+1u;
            }
            uv=(float2(lo%CAUSTIC_GUIDE_SIDE,lo/CAUSTIC_GUIDE_SIDE)+square)/CAUSTIC_GUIDE_SIDE;
        }
        direction=cone_direction_h(cone,uv);
    }
    float3 local=along_h(cone.xyz,direction);
    density=(1-guide_mass)*(point_source?.25:max(0,dot(direction,normal)))/PI_H;
    if(guided||local.z>=1-cone.w){
        if(!guided)uv=float2((1-local.z)/cone.w,frac(atan2(local.y,local.x)/TAU_H));
        uint2 xy=min(uint2(saturate(uv)*CAUSTIC_GUIDE_SIDE),CAUSTIC_GUIDE_SIDE-1u);
        uint bin=xy.x+xy.y*CAUSTIC_GUIDE_SIDE;
        uint mass=guide_prefix_h(family,bin)-(bin>0?guide_prefix_h(family,bin-1u):0);
        // Size the footprint by the expected density of deposits, not just
        // the launches. A uniform prior bounds the bandwidth at sparse bins.
        if(mass>0)acceptance=float(mass+1u)/float(9u*guide_trials_h+2u);
        float relative_density=(1-learned_mass)+learned_mass*float(guide_size_h*mass)/float(max(total,1u));
        density+=guide_mass*relative_density/(TAU_H*cone.w);
    }
    return direction;
}

bool launch_photon_h(uint2 cell,uint seed,out PathH path,out float3 flux,out TiFootprint beam){
    beam=(TiFootprint)0;
    uint count=PHOTON_EXTENT.x*PHOTON_EXTENT.y;
    uint family=CAUSTIC_SEPARATE_POINT_GUIDE?(cell.x&1u):2u;
    float3 normal;
    float inverse_mass;
    if(!photon_emitter_h(seed,family,path,flux,normal,inverse_mass))return false;
    uint2 extent=PHOTON_EXTENT;
    float footprint_mass=inverse_mass;
    if(family<2u){
        // Give each emission model a stratum of equally many walks.
        // Keep the old power proposal's footprint scale independent
        // of this reallocation. Only the flux uses the actual PDF.
        uint point_mass=mesh_prefix_h(LAMPS.z);
        uint total_mass=mesh_prefix_h(settings.features.z);
        uint family_mass=family==0u?total_mass-point_mass:point_mass;
        footprint_mass*=float(total_mass)/float(family_mass);
        inverse_mass*=2;
        cell.x>>=1u;
        extent.x>>=1u;
    }
    float2 square=(float2(cell)+float2(uniform_h(seed+4u),uniform_h(seed+5u)))/float2(extent);
    float density,acceptance;
    path.dir=photon_direction_h(path.org,normal,square,seed,density,acceptance);
    float cosine=all(normal==0)?1:saturate(dot(path.dir,normal));
    if(cosine<=0||density<=0)return false;
    float inverse_density=(inverse_mass/float(count))/density;
    flux*=cosine*inverse_density;
    // Aim for 32 expected deposits per directional ellipse. For an isolated
    // area emitter this limits the density estimator's relative noise to
    // roughly 20% before clipping and occlusion. Keep the derivative local.
    float spread=min(.1,sqrt((32./PI_H)*((footprint_mass/float(count))/density)/acceptance));
    beam.vx=spread*side_h(path.dir);
    beam.vy=cross(path.dir,beam.vx);
    return true;
}

void splat_flux_h(uint address,float value){
    if(value==0)return;
    uint old=photon_grid.Load(address);
    [allow_uav_condition][loop]for(;;){
        uint next=asuint(asfloat(old)+value);
        uint observed;
        photon_grid.InterlockedCompareExchange(address,old,next,observed);
        if(observed==old)break;
        old=observed;
    }
}

void splat_beam_h(Patch hit,TiFootprint beam,float3 flux){
    float4 clip=project_h(float4(hit.x,1),12u);
    if(clip.w<=0 || !all(isfinite(flux)) || !any(flux!=0))return;
    float2 center=raster_h(clip);
    float4 u=project_h(float4(beam.dx,0),12u);
    float4 v=project_h(float4(beam.dy,0),12u);
    float2 scale=float2(SIZE)*float2(.5,-.5)/clip.w;
    float2 axis_u=scale*(u.xy-clip.xy*(u.w/clip.w));
    float2 axis_v=scale*(v.xy-clip.xy*(v.w/clip.w));
    if(!all(isfinite(float4(axis_u,axis_v))))return;
    // H46. Average the two projected variances so the radial kernel keeps
    // the original footprint's total second moment without a preferred axis.
    // Apply the existing bound on differential length before squaring.
    const float radius_limit=16.;
    const float radius2_limit=radius_limit*radius_limit;
    float2 component_max=max(abs(axis_u),abs(axis_v));
    float prescale=radius_limit/max(radius_limit,max(component_max.x,component_max.y));
    axis_u*=prescale;
    axis_v*=prescale;
    float2 lengths2=float2(dot(axis_u,axis_u),dot(axis_v,axis_v));
    float contraction=min(1.,radius2_limit/max(1.,max(lengths2.x,lengths2.y)));
    float radius2=min(radius2_limit,1.+.5*contraction*(lengths2.x+lengths2.y));
    float extent=sqrt(radius2);
    if(any(center+extent<0)||any(center-extent>=float2(SIZE)))return;
    int2 lo=int2(max(0,floor(center-extent-.5)));
    int2 hi=int2(min(float2(SIZE)-1,ceil(center+extent-.5)));
    TiFootprint camera=ti_camera_frame(hit.x,toward_eye(hit.x),hit.ng);
    float world_area=length(cross(camera.dx,camera.dy));
    if(world_area<=0)return;
    float inv_radius2=rcp(radius2);
    float3 gain=flux*(2./(PI_H*PI_H))*(inv_radius2/world_area);
    if(!all(isfinite(gain)))return;
    float plane=max(length(camera.dx),length(camera.dy));
    [loop]for(int y=lo.y;y<=hi.y;++y){
        [loop]for(int x=lo.x;x<=hi.x;++x){
            float2 d=float2(x,y)+.5-center;
            float q=dot(d,d)*inv_radius2;
            if(q>=1)continue;
            uint2 p=uint2(x,y);
            float4 world=position_h(p);
            if(world.w==0||uint(receiver(p,1u).x)!=hit.primitive.x||dot(geom_h(p),hit.ng)<=0)continue;
            if(abs(dot(hit.ng,world.xyz-hit.x))>plane||dot(tag_h(p).xyz,hit.v)<=0)continue;
            uint address=12u*pixel_index(p);
            float3 value=gain*(1-q);
            splat_flux_h(address,value.x);
            splat_flux_h(address+4u,value.y);
            splat_flux_h(address+8u,value.z);
        }
    }
}
#endif

bool trace_beam_h(PathH a,TiHit h,TiFootprint beam,BeamSpectrum spectrum,float3 flux){
    float3 incident=a.dir;
    bool dispersed=false;
    bool explicit_rgb=false;
    bool spectral=spectrum.band==wavelength_band_h;
    bool clear=spectrum.band==clear_band_h;
    [loop]for(;;){
        Boundary boundary;
#if STAGE_trace_caustic
        float3 normal_diff[2];
        Patch hit=decode_footprint_h(h,-a.dir,0,beam,boundary,normal_diff);
#else
        Patch hit=decode_hit(h,-a.dir,0,false,boundary);
#endif
        a.weight*=ti_beer(ti_volume(a.medium),h.t,true);
        if(hit.m.glass==0){
            // Mixed chains are owned by the original RGB estimator. A
            // pure Abbe chain is owned only by the wavelength estimator.
            bool owned=spectral||CAUSTIC_OBSERVER==0u||explicit_rgb;
            bool landed=owned&&(clear?!dispersed:dispersed)&&a.medium.depth==0&&
                beam_bends_h(incident,a.dir)&&beam_receiver_h(hit.m);
#if STAGE_trace_caustic
            if(landed)
                splat_beam_h(hit,beam,flux*a.weight*spectrum.response);
#endif
            return landed;
        }
        if(clear&&boundary.dispersion!=0)return false;
        explicit_rgb=explicit_rgb||boundary.dispersion>0;
        if(spectral&&explicit_rgb)return false;
        float ior=spectral?max(1.,hit.m.ior-min(0.,boundary.dispersion)*spectrum.cauchy)
                          :ti_band_ior(hit.m.ior,boundary.dispersion,min(spectrum.band,2u));
        TiInterface face=interface_ior_h(hit,a.medium,ior);
        dispersed=dispersed||boundary.dispersion!=0;
        LobesH lobes=interface_lobes_h(hit,face,hit.m.n);
        bool transmit=any(lobes.transmission>0);
        if(!beam_step_h(hit,boundary,lobes,transmit,a.medium.depth))return false;
        if(!continue_path(a,hit,lobes,transmit)||!scene_cast(a,h))return false;
#if STAGE_trace_caustic
        beam=ti_propagate(beam,hit.v,hit.m.n,normal_diff,a.dir,face.from_ior/face.to_ior,transmit,true,h);
#endif
    }
}

#if STAGE_plan_caustic
void plan_caustic(uint2 cell){
    uint family=cell.y/CAUSTIC_GUIDE_SIDE;
    cell.y%=CAUSTIC_GUIDE_SIDE;
    uint bin=cell.x+cell.y*CAUSTIC_GUIDE_SIDE;
    uint survives=0;
    [loop]for(uint i=0;i<guide_trials_h;++i){
        uint seed=mix_h(((i+family*guide_trials_h)*guide_size_h+bin)^mix_h(settings.options.x+0x5a413d27u));
        PathH path;
        float3 power,normal;
        float inverse_mass;
        if(!photon_emitter_h(seed,family,path,power,normal,inverse_mass))continue;
        float4 cone=photon_cone_h(path.org);
        if(cone.w==0)continue;
        float2 uv=(float2(cell)+float2(uniform_h(seed+4u),uniform_h(seed+5u)))/CAUSTIC_GUIDE_SIDE;
        path.dir=cone_direction_h(cone,uv);
        if(any(normal!=0)&&dot(path.dir,normal)<=0)continue;
        BeamSpectrum spectrum;
        uint trial=CAUSTIC_CLEAR?i>>1u:i;
        if(CAUSTIC_CLEAR&&((CAUSTIC_OBSERVER==0u&&!CAUSTIC_RGB)||(i&1u)==0u))
            spectrum=clear_beam_h();
        else if(CAUSTIC_OBSERVER!=0u&&(!CAUSTIC_RGB||(trial&1u)==0u))
            spectrum=wavelength_beam_h(uniform_h(seed+6u));
        else spectrum=rgb_beam_h(trial%3u);
        TiHit h;
        if(scene_cast(path,h)&&trace_beam_h(path,h,(TiFootprint)0,spectrum,0))++survives;
    }
    photon_grid.Store(guide_base_h(family)+4u*bin,survives);
}
#endif

#if STAGE_trace_caustic
void trace_caustic(uint2 cell){
    PathH path;
    TiFootprint beam;
    float3 flux;
    uint sample=cell.x+cell.y*PHOTON_EXTENT.x;
    uint seed=mix_h(sample^mix_h(settings.options.x));
    if(!launch_photon_h(cell,seed,path,flux,beam))return;
    TiHit h;
    if(!scene_cast(path,h))return;
    Boundary boundary;
    Patch first=decode_hit(h,-path.dir,0,false,boundary);
    if(!beam_interface_h(first,boundary,interface_h(first,boundary,path.medium,1u)))return;
    beam.dx=ti_on_plane(h.t*beam.vx,path.dir,h.normal);
    beam.dy=ti_on_plane(h.t*beam.vy,path.dir,h.normal);
    if(CAUSTIC_CLEAR)trace_beam_h(path,h,beam,clear_beam_h(),flux);
    if(CAUSTIC_RGB){
        [loop]for(uint band=0;band<3u;++band)
            if(flux[band]>0)trace_beam_h(path,h,beam,rgb_beam_h(band),flux);
    }
    if(CAUSTIC_OBSERVER!=0u){
        // Match the existing three walks per source sample. Stratify the
        // wavelength CDF and keep the same wavelength at every interface.
        [loop]for(uint i=0;i<3u;++i){
            float u=(float(i)+uniform_h(seed+9u+i))/3.;
            trace_beam_h(path,h,beam,wavelength_beam_h(u),flux/3.);
        }
    }
}
#endif
#endif
