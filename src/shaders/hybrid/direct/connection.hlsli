
// H6. A canonical sample is (emitter index, unit square). The mapping
// to a solid angle is evaluated at the actual receiver on every replay.
struct SampleH {
    uint light;
    float2 uv;
#if LIGHT_POOL
    uint pool_slot;
#endif
};
// The light connection and the BSDF ray must see the same occluders.
// Thin-sheet transmission, fractional coverage and NEE exclusions can
// give the two techniques different visibility domains.
#if (STAGE_trace_optical || STAGE_trace_sample) && CLOSED_MEDIA && defined(TI_OPAQUE_SCENE) && !HY_SHEET_GUIDES && !TI_NEE_EXCLUSIONS
#define DIELECTRIC_RETURN_MIS 1
#else
#define DIELECTRIC_RETURN_MIS 0
#endif
struct Incident {
    float3 irradiance;
    float3 glossy;
    float reflection_pdf;
#if DIELECTRIC_RETURN_MIS
    float3 flux;
#endif
    float3 dir;
    float distance;
    uint2 end;
};
SampleH make_sample(uint key,float2 uv){
    SampleH s;
    s.light=key;
    s.uv=uv;
#if LIGHT_POOL
    s.pool_slot=~0u;
#endif
    return s;
}
float3 diffuse_response(SurfaceH s,float cosine){
    return cosine>=0?(1-s.back)*cosine:s.back*s.back_color*(-cosine);
}
float sample_target(Incident v,float3 rho){
    float3 x=rho*v.irradiance+v.glossy;
    return max(0,ti_luma(x));
}
float sample_target(Incident v,Patch s){
    return sample_target(v,diffuse_h(s.m,s.v));
}
Incident evaluate_connection(Patch s,float3 dir,float3 flux,float t,uint2 end,bool finite_gloss){
    Incident result=(Incident)0;
    float cos_base=dot(s.ng,dir);
    float cos_shading=dot(s.m.n,dir);
    if(cos_shading*cos_base<=0 && (s.m.flags&SURFACE_CURVED)==0)return result;
    result.dir=dir;
#if DIELECTRIC_RETURN_MIS
    result.flux=flux;
#endif
    result.distance=t;
    result.end=end;
    result.irradiance=flux*diffuse_response(s.m,cos_shading)/PI_H;
    if(finite_gloss)result.glossy=flux*spec_response(s,dir,result.reflection_pdf);
    return result;
}

// D86, H29. Reuse Tileink's solid-angle proposal for fresh secondary
// mesh-light draws. Screen-space reservoir replay keeps area samples.
struct MeshConeH {
    float3 corner;
    float3 edge_u;
    float3 edge_v;
    float half_angle;
};

MeshConeH mesh_cone_h(uint key,uint kind,float3 receiver){
    MeshConeH cone;
    cone.edge_u=TI_LOAD(emitters,ti_emitter_at(key,2u)).xyz;
    cone.edge_v=TI_LOAD(emitters,ti_emitter_at(key,3u)).xyz;
    float3 center=TI_LOAD(emitters,ti_emitter_at(key,1u)).xyz-receiver;
    cone.corner=center-(cone.edge_u+cone.edge_v)/3;
    float3 b=cone.corner+cone.edge_u,c=cone.corner+cone.edge_v;
    float det=dot(cone.corner,cross(cone.edge_u,cone.edge_v));
    float la=length(cone.corner),lb=length(b),lc=length(c);
    float norm=la*lb*lc;
    float denom=norm+lc*dot(cone.corner,b)+la*dot(b,c)+lb*dot(c,cone.corner);
    float angle=atan2(abs(det),denom);
    // Classify the stable angular range before drawing either variate.
    // Reverse evaluation uses exactly the same classification.
    cone.half_angle=angle>=.00015f&&angle<=3.11f&&norm>0&&
        (det<0||kind==5u)?angle:0;
    return cone;
}

TiEmitterRay draw_mesh_cone(uint key,MeshConeH cone,float2 xi){
    float3 a=normalize(cone.corner);
    float3 b=normalize(cone.corner+cone.edge_u);
    float3 c=normalize(cone.corner+cone.edge_v);
    float3 tangent=normalize(cross(cross(a,c),a));
    // Invert the area of the spherical subtriangle ABE, with E on AC.
    // Then draw uniformly in the cosine along the great circle BE.
    float sine,cosine;
    sincos(cone.half_angle*xi.x,sine,cosine);
    float x=abs(dot(cross(a,b),tangent))*cosine-dot(b,tangent)*sine;
    float y=.5f*dot(a+b,a+b)*sine;
    float3 end=((x*x-y*y)*a+2*x*y*tangent)/max(x*x+y*y,1.e-30f);
    float mu=clamp(1-xi.y*(1-dot(b,end)),-1,1);
    float3 direction=mu*b+sqrt(saturate((1-mu)*(1+mu)))*unit_h(cross(cross(b,end),b),0);
    float3 cross_ray=cross(cone.corner,direction);
    float det=dot(direction,cross(cone.edge_u,cone.edge_v));
    if(det==0)return (TiEmitterRay)0;
    float2 bary=max(0,float2(dot(cone.edge_v,cross_ray),-dot(cone.edge_u,cross_ray))/det);
    bary/=max(1,bary.x+bary.y);
    float3 delta=cone.corner+bary.x*cone.edge_u+bary.y*cone.edge_v;
    TiEmitterRay ray=(TiEmitterRay)0;
    ray.distance_to_light=length(delta);
    ray.direction=unit_h(delta,b);
    ray.emission=TI_LOAD(emitters,ti_emitter_at(key,0u)).xyz;
    ray.density=rcp(2*cone.half_angle);
    ray.cone=1;
    ti_mesh_endpoint(key,bary,ray);
    return ray;
}

Incident connection(Patch s,SampleH draw,bool secondary,out float emitter_pdf){
    emitter_pdf=0;
    uint id=draw.light;
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(id,0u)).w);
    if(kind==6u && TI_RAW(42u).w!=0u){
        // The Jacobian cancels cosine for the constant sky. Two-sided
        // receivers pick a hemisphere in proportion to the corresponding lobe.
        float weight=s.m.back;
        bool rear=draw.uv.x<weight;
        float p=rear?weight:1-weight;
        float2 uv=float2((draw.uv.x-(rear?0:weight))/max(1.e-20,p),draw.uv.y);
        float3 dir=cosine_h(saturate(uv),rear?-s.m.n:s.m.n);
        emitter_pdf=p*abs(dot(s.m.n,dir))/PI_H;
        return evaluate_connection(s,dir,sky_color(dir)/max(1.e-20,emitter_pdf),INF_H,~0u,secondary||!optical_lobe(s.m));
    }
    MeshConeH cone=(MeshConeH)0;
    if(secondary&&(kind==4u||kind==5u))cone=mesh_cone_h(id,kind,s.x);
    TiEmitterRay r;
#if LIGHT_POOL
    if(secondary&&kind==6u&&draw.pool_slot!=~0u&&LAMPS.w!=0u){
        uint2 at=uint2(draw.pool_slot&255u,draw.pool_slot>>8u);
        float4 direction=TI_LOAD(light_pool,at+uint2(0,256u));
        r=(TiEmitterRay)0;
        r.direction=direction.xyz;
        r.density=direction.w;
        r.distance_to_light=INF_H;
        r.cone=1;
        r.endpoint=~0u;
        r.emission=TI_LOAD(light_pool,at+uint2(0,512u)).rgb;
    }else
#endif
    if(cone.half_angle>0)r=draw_mesh_cone(id,cone,draw.uv);
    else r=ti_light_ray(id,kind,s.x,draw.uv-.5);
    if(r.distance_to_light<=0||r.cone<=0)return (Incident)0;
    float intensity=r.density>0?rcp(r.density):kind==0u?1:rcp(max(1.e-20,r.distance_to_light*r.distance_to_light));
    float3 color=r.emission;
#if TI_POINT_PROGRAM
    if(kind==6u)color=ti_program_sky(r.direction,color);
#endif
    // An intersectable emitter is evaluated by the reflection estimator
    // when that estimator owns the lobe. Analytic emitters always need NEE.
    if(kind>=4u)emitter_pdf=r.density;
    bool nee=kind<4u||secondary||!optical_lobe(s.m);
    return evaluate_connection(s,r.direction,color*(intensity*r.cone),r.distance_to_light,r.endpoint,nee);
}

Incident connection(Patch s,SampleH draw,bool secondary){
    float unused;
    return connection(s,draw,secondary,unused);
}

#if HY_SHEET_GUIDES
// The shared visibility traversal multiplies candidate sheet transmission
// without imposing a traversal order. Covered and uncovered areas enter once.
float3 ti_shadow_sheet_filter(uint2 id,float2 uv,float3 position,float3 direction,float distance){
    float opacity=saturate(ti_coverage(id.x,id.y,uv,false));
    if(opacity==0)return 1;
    uint row=objects.Load(88u+80u*id.x);
    if(row>=TI_ROWS(0).y)return 1-opacity;
#if !TI_POINT_PROGRAM
    // A transmission map scales the base factor. At zero the covered area
    // blocks the ray without evaluating the blocker geometry or textures.
    // Keep procedural transmission and fractional alpha on their existing paths.
    [branch]if(read_image(0,int2(8,row)).z==0)return 1-opacity;
#endif
    TiHit h=(TiHit)0;
    h.t=distance; h.obj=id.x; h.prim=id.y; h.uv=uv;
    ti_resolve_geometry(h,direction,true);
    SurfaceH m=decode_hit(h,-direction,0).m;
    float3 filter=0;
    if((m.flags&SURFACE_SHEET)!=0 && m.glass>0){
        float f=transmitted_h(saturate(dot(-direction,m.n)),1/m.ior);
        filter=(1-glass_f(f,m))*saturate(m.albedo)*m.glass*(1-m.metal);
    }
    return lerp(1,filter,opacity);
}
#endif
// H22, D85. For a smooth convex receiver the flat triangle can turn away
// before the interpolated normal does. Estimate the missing height from
// the posed vertex tangent planes, independently of any normal map.
float3 smooth_shadow_offset(Patch s,float3 l){
    [branch]if((s.m.flags&SURFACE_CURVED)==0 || s.m.back>0 || s.m.glass>0 ||
               dot(s.ng,l)>=0 || dot(s.m.n,l)<=0)return 0;
    float3 a,b,c;
    uint3 ids;
    float3x3 world=(float3x3)ti_indexed_triangle(s.primitive.x,s.primitive.y,a,b,c,ids);
    float3x3 cof=float3x3(cross(world[1],world[2]),cross(world[2],world[0]),cross(world[0],world[1]));
    float4 info=ti_table(objects,1u+5u*s.primitive.x);
    bool posed=info.w<0;
    uint stream=uint(info.x)*3u+(posed?2u:0u);
    uint stride=posed?(info.w<-255?48u:32u):uint(info.w);
    float3 e=mul(world,b-a),f=mul(world,c-a);
    float3 local[3]={float3(0,0,0),e,f};
    float3 w=float3(1-s.bary.x-s.bary.y,s.bary);
    float3 p=w.y*e+w.z*f;
    float3 lift=0,smooth_n=0;
    [unroll]for(uint i=0;i<3u;++i){
        float3 raw=asfloat(TI_MESH(stream).Load3(stride*ids[i]+(posed?16u:12u)));
        if(!any(raw))return 0;
        float3 n=unit_h(mul(cof,raw),s.ng);
        if(dot(n,s.ng)<0)n=-n;
        smooth_n+=w[i]*n;
        lift+=w[i]*dot(local[i]-p,n)*n;
    }
    // Constant normals cancel. Reject inward and roundoff-sized shifts.
    // On a short arc the tangent projection is twice the sagitta.
    float tolerance=4.76837158203125e-7f*max(length(e),length(f));
    if(dot(smooth_n,l)<=0 || dot(lift,s.ng)<=tolerance)return 0;
    return 0.5*lift;
}

struct ShadowSegment {
    float3 origin,dir;
    float distance;
};
// Keep the BSDF, reservoir weight and finite light endpoint fixed. Use
// the same segment for transmission and any blocker-distance query.
float3 visibility_rgb(Patch s,Incident light,out ShadowSegment ray){
    ray.origin=s.x;
    ray.dir=light.dir;
    ray.distance=light.distance;
    if(light.distance<=0)return 0;
    float3 offset=smooth_shadow_offset(s,light.dir);
    if(any(offset!=0)){
        ray.origin+=offset;
        if(light.distance<INF_H){
            float3 delta=light.distance*light.dir-offset;
            ray.distance=length(delta);
            if(ray.distance<=0)return 0;
            ray.dir=delta/ray.distance;
        }
    }
#if HY_SHEET_GUIDES
    TiShadowSheet sheets=ti_shadow_sheet(true);
    float coverage=ti_trace_transmittance(ray.origin,ray.dir,0,ray.distance,s.primitive,light.end,255u,s.ng,false,true,sheets);
    return sheets.tint*coverage;
#else
    return ti_transmittance(ray.origin,ray.dir,0,ray.distance,s.primitive,light.end,255u,s.ng,false,true);
#endif
}
float3 visibility_rgb(Patch s,Incident light){
    ShadowSegment unused;
    return visibility_rgb(s,light,unused);
}
float blocker_distance(Patch s,ShadowSegment ray,float miss){
    if(ray.distance<=0)return miss;
    TiHit hit;
    if(ti_closest_from(ray.origin,ray.dir,0,ray.distance,255u,s.primitive,hit))return hit.t;
    return miss;
}
TiEmitterRay key_emitter_h(float2 u){
    float radius=KEY_AXIS.w;
    float3 d=KEY_AXIS.xyz;
    float weight=1;
    if(radius>0){
        float cap=2*pow(sin(.5*radius),2);
        float f=u.x;
        if(DAYLIGHT_KEY){
            // H30. The baked disk uses 0.4 + 0.6 sqrt(1 - f) in
            // solid-angle coordinates. Its normalized density is an
            // equal mixture of the uniform and limb distributions.
            f=f<.5?2*f:1-pow(2*(1-f),2./3.);
        }
        float height=cap*f;
        d=around_h(d,float3(azimuth(u.y)*sqrt(height*(2-height)),1-height));
        // The mean of f is 0.45 for the limb law and 0.5 for a
        // uniform cap. Preserve normal irradiance in either case.
        weight=rcp(1-(DAYLIGHT_KEY?.45:.5)*cap);
    }
    TiEmitterRay r=(TiEmitterRay)0;
    r.direction=d;
    r.distance_to_light=INF_H;
    r.emission=KEY_COLOR.rgb*weight;
    r.endpoint=~0u;
    r.cone=1;
    return r;
}
Incident key_connection(Patch s,float2 u){
    if(KEY_COLOR.w==0)return (Incident)0;
    TiEmitterRay key=key_emitter_h(u);
    // An optical path that escapes already sees the full solar disk.
    bool glossy=!DAYLIGHT_KEY||!optical_lobe(s.m);
    return evaluate_connection(s,key.direction,key.emission,key.distance_to_light,key.endpoint,glossy);
}
#if DAYLIGHT_PRIMARY
// The sky occupies the final emitter range. Keep all earlier ranges,
// replace its mass by the ambient fraction and return the exact new PDF.
uint daylight_light(float xi,out float inverse_mass,uint skip){
    uint sky_key=LAMPS.x-1u;
    inverse_mass=1;
    if(sky_key==skip)return sky_key;
    uint prefix=skip>0?uint(TI_LOAD(light_distribution,ti_power_at(skip-1u)).w):0u;
    uint sky_mass=uint(TI_LOAD(light_distribution,ti_power_at(sky_key)).z);
    uint lights_mass=ti_at_total(light_distribution,LAMPS.x)-prefix-sky_mass;
    uint ambient_mass=max(1u,uint(round(float(sky_mass)*asfloat(settings.features.y))));
    uint total=lights_mass+ambient_mass;
    uint ticket=min(total-1u,uint(xi*float(total)));
    if(ticket>=lights_mass){
        inverse_mass=float(total)/float(ambient_mass);
        return sky_key;
    }
    uint key=ti_static_find_ticket(light_distribution,LAMPS.x,ticket+prefix);
    inverse_mass=float(total)/TI_LOAD(light_distribution,ti_power_at(key)).z;
    return key;
}
#endif

uint emitter_prefix_h(uint key){
    if(key==0)return 0;
    uint tail=key-1u, page=tail/1024u;
    uint prefix=page==0?0:uint(TI_LOAD(light_distribution,uint2(page-1u,1u)).w);
    return prefix+uint(TI_LOAD(light_distribution,ti_power_at(tail)).w);
}

SampleH choose_light(uint2 pixel,uint stream,uint i,out float inv){
#if LIGHT_POOL
    uint index=mix_h(dimension_seed(pixel,stream)+i);
    float4 record=TI_LOAD(light_pool,uint2(index&255u,(index>>8)&255u));
    inv=record.w;
    SampleH sample=make_sample(uint(record.x),record.yz);
    sample.pool_slot=index&65535u;
    return sample;
#else
    float2 u=sample_square(pixel,stream,i);
    float2 q=sample_square(pixel,stream+1u,i);
#if DAYLIGHT_PRIMARY
    uint key=daylight_light(q.x,inv,LAMPS.y);
#else
    uint key=ti_static_draw(light_distribution,LAMPS.x,q.x,inv,LAMPS.y);
#endif
    return make_sample(key,u);
#endif
}
float3 sum_incident(Patch s,Incident light){
    return diffuse_h(s.m,s.v)*light.irradiance+light.glossy;
}
