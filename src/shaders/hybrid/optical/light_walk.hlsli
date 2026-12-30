// H55. Start on the actual emissive triangle and walk real rough
// transmission and reflection events. Deposit incident flux at the first
// matte receiver. The camera still traces its own optical path to it.
bool launch_optical_light(uint seed,out PathH ray){
    ray=new_path();
    uint mesh_end=OPTICAL_MESH_END;
    uint first=emitter_prefix_h(LAMPS.z);
    uint end=emitter_prefix_h(mesh_end);
    if(end<=first)return false;
    uint mass=end-first;
    uint ticket=first+min(mass-1u,uint(uniform_h(seed)*float(mass)));
    uint key=ti_static_find_ticket(light_distribution,mesh_end,ticket);
    float inverse_mass=float(mass)/TI_LOAD(light_distribution,ti_power_at(key)).z;
    float4 source=TI_LOAD(emitters,ti_emitter_at(key,0u));
    if(source.w!=4&&source.w!=5)return false;
    float3 u=TI_LOAD(emitters,ti_emitter_at(key,2u)).xyz;
    float3 v=TI_LOAD(emitters,ti_emitter_at(key,3u)).xyz;
    float3 cross_edges=cross(u,v);
    float area2=length(cross_edges);
    if(area2<=0)return false;
    float3 n=cross_edges/area2;
    if(source.w==5&&uniform_h(seed+1u)<.5)n=-n;
    float t=uniform_h(seed+2u);
    float along=uniform_h(seed+3u);
    float2 bary=sqrt(t)*float2(1-along,along);
    TiEmitterRay light=(TiEmitterRay)0;
    light.emission=source.rgb;
    ti_mesh_endpoint(key,bary,light);
    if(!any(light.emission>0))return false;
    ray.org=TI_LOAD(emitters,ti_emitter_at(key,1u)).xyz
        +(bary.x-1./3.)*u+(bary.y-1./3.)*v;
    ray.surface=light.endpoint;
    float2 sample=float2(uniform_h(seed+4u),uniform_h(seed+5u));
    ray.dir=cosine_h(sample,n);
    float4 target=OPTICAL_LIGHT_TARGET;
    float3 offset=target.xyz-ray.org;
    float distance_sq=dot(offset,offset);
    float radius_sq=target.w*target.w;
    float density=dot(ray.dir,n)/PI_H;
    if(distance_sq>radius_sq){
        float3 axis=offset*rsqrt(distance_sq);
        float sine_sq=radius_sq/distance_sq;
        float cone=sine_sq/(1+sqrt(1-sine_sq));
        if(uniform_h(seed+6u)<.5){
            float z=1-sample.x*cone;
            ray.dir=around_h(axis,float3(azimuth(sample.y)*sqrt(saturate(1-z*z)),z));
        }
        density=.5*(saturate(dot(ray.dir,n))/PI_H+
            (dot(ray.dir,axis)>=1-cone?rcp(TAU_H*cone):0));
    }
    float cosine=dot(ray.dir,n);
    if(cosine<=0||density<=0)return false;
    ray.weight=light.emission*(area2*(source.w==5?1:.5)*inverse_mass*cosine/density);
    return all(isfinite(ray.weight));
}
void trace_optical_light(uint2 p){
    uint id=p.x+p.y*OPTICAL_LIGHT_WIDTH;
    uint seed=mix_h(id^mix_h(FRAME_NO+settings.options.x));
    PathH ray;
    if(!launch_optical_light(seed,ray))return;
    uint limit=min(OPTICAL_LIGHT_DEPTH,event_limit()-1u);
    bool rough=false;
    uint reverse_layers=0;
    uint terminal_reflection=0;
    [loop]for(uint step=0u;step<=limit;++step){
        TiHit h;
        if(!scene_cast(ray,h))return;
        Boundary material;
        Patch hit=decode_hit(h,-ray.dir,0,false,material);
        TiInterface face=interface_h(hit,material,ray.medium,1u);
        TiVolume volume=ti_volume(ray.medium);
        if(face.op==3u&&hit.m.glass>0&&(hit.m.flags&SURFACE_OPEN)==0)volume=material.volume;
        ray.weight*=ti_beer(volume,h.t,true);
        if(hit.m.glass==0){
            if(!rough||hit.m.back>0||(hit.m.flags&SURFACE_FLAT)!=0||!any(diffuse_h(hit.m,hit.v)>0))return;
            float energy=ti_luma(ray.weight);
            if(energy<=0||!isfinite(energy))return;
            uint at=optical_light_record(id);
            optical_light_grid.Store4(at,uint4(asuint(hit.x),h.obj));
            uint path=step|(reverse_layers<<8u)|terminal_reflection;
            optical_light_grid.Store4(at+16u,uint4(asuint(hit.ng),path));
            optical_light_grid.Store3(at+32u,asuint(ray.weight));
            uint bucket=optical_light_bucket(int3(floor(optical_light_cell(hit.x))),h.obj);
            uint slot=mix_h(seed+401u)&(OPTICAL_LIGHT_SLOTS-1u);
            uint previous;
            uint address=4u*(bucket*OPTICAL_LIGHT_SLOTS+slot);
            optical_light_grid.InterlockedExchange(address,id+1u,previous);
            optical_light_grid.Store(at+44u,previous);
            return;
        }
        if(step==limit||(hit.m.flags&(SURFACE_SHEET|SURFACE_OPEN))!=0)return;
        rough=rough||hit.m.rough>0;
        uint dim=seed+16u*step;
        LobesH lobes=split_interface(hit,face,float2(uniform_h(dim+7u),uniform_h(dim+8u)));
        float r=ti_luma(lobes.reflection),t=ti_luma(lobes.transmission);
        if(r+t<=0)return;
        float reflection=r/(r+t);
        bool through=uniform_h(dim+9u)>=reflection;
        // No medium is attached to the emitter. On its first back-face hit
        // the light walk infers an interior that the camera has entered.
        if(step==0u&&face.op==3u&&hit.m.rough>0&&!through)
            terminal_reflection=OPTICAL_TERMINAL_REFLECTION;
        // The user's layer limit is relative to the camera. Store the
        // count in reverse order and apply its remaining budget at lookup.
        ray.layers=0;
        if(!continue_path(ray,hit,lobes,through))return;
        ray.weight/=through?1-reflection:reflection;
        if(through){
            reverse_layers+=uint(face.op==2u||face.op==3u);
            // Recover the optical renderer's radiance convention after
            // the projected-area Jacobian of the reverse launch.
            float quotient=face.from_ior/face.to_ior;
            ray.weight*=quotient*quotient;
        }
    }
}
