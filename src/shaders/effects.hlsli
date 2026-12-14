// All spatial math uses the jittered camera which wrote the depth buffer.
struct Params{
    float4x4 camera;
    float4x4 inverse_camera;
    float4 eye;
    float4 light;
    float4 energy;
    float4 extent;
    float4 lens;
    float4 strength;
    float4 sky;
    float4x4 shadow;
    float4 tiles;
    float4 splits;
    float4 transition;
    float4 forward;
    float4x4 projections[4];
    float4 sea;
    float4 absorption;
};
/* DISPLAY */
float unpack_z(float4 v){
    return dot(v.rgb,float3(255,65280,16711680))/16777215.0f;
}
float4 ndc_at(int2 p,Params cfg,float4 z){
    float2 uv=(float2(p)+0.5f)/cfg.extent.xy;
    return float4(uv*float2(2,-2)+float2(-1,1),unpack_z(z),1);
}
float3 point_at(int2 p,Params cfg,float4 z){
    float4 h=TRANSFORM(cfg.inverse_camera,ndc_at(p,cfg,z));
    return h.xyz/max(h.w,1e-8f);
}
float view_depth(int2 p,Params cfg,float4 z){
    return 1.0f/max(TRANSFORM(cfg.inverse_camera,ndc_at(p,cfg,z)).w,1e-8f);
}
bool outside(int2 p,Params cfg){return any(p<0)||any(p>=int2(cfg.extent.xy));}
// Traverse the reflected world ray and refine its first depth crossing.
// Misses leave the IBL term intact. Reject back faces and silhouette leaks.
float4 trace_specular(Params cfg,IMAGE img,IMAGE depth,IMAGE normal_map,
                      float3 world,float3 ray,float3 normal){
    float unit=max(length(world-cfg.eye.xyz),0.001f);
    float3 start=world+normal*unit*0.002f;
    float lo=0.0f;
    for(int i=1;i<=48;i++){
        float u=float(i)/48.0f;
        float hi=unit*(0.008f+3.0f*u*u);
        float4 h=TRANSFORM(cfg.camera,float4(start+hi*ray,1));
        if(h.w<=0.0f||h.z<=0.0f||h.z>=h.w)break;
        float2 uv=h.xy/h.w*float2(0.5f,-0.5f)+0.5f;
        if(any(uv<0.0f)||any(uv>=1.0f))break;
        int2 q=int2(uv*cfg.extent.xy);
        float4 z=FETCH(depth,q);
        if(z.a==0.0f||unpack_z(z)>h.z/h.w){lo=hi;continue;}
        float delta=h.w-view_depth(q,cfg,z);
        if(delta>unit*0.04f+(hi-lo))break;
        for(int j=0;j<5;j++){
            float mid=(lo+hi)*0.5f;
            float4 m=TRANSFORM(cfg.camera,float4(start+mid*ray,1));
            float2 at=m.xy/m.w*float2(0.5f,-0.5f)+0.5f;
            int2 r=int2(at*cfg.extent.xy);
            if(outside(r,cfg))break;
            float4 tap=FETCH(depth,r);
            if(tap.a>0.0f&&unpack_z(tap)<=m.z/m.w){hi=mid;q=r;delta=m.w-view_depth(r,cfg,tap);uv=at;}
            else lo=mid;
        }
        if(delta>unit*0.035f||dot(FETCH(normal_map,q).xyz*2.0f-1.0f,ray)>=0.0f)break;
        float2 fade=saturate(min(uv,1.0f-uv)*12.0f);
        float4 hit=FETCH(img,q);
        return float4(hit.rgb,fade.x*fade.y*(1.0f-u));
    }
    return float4(0,0,0,0);
}
// Integrate the same shadow volume used by surfaces. Volumetric samples
// have no receiver plane and therefore require no normal-dependent bias.
float shadow_sample(IMAGE shadows,int2 texel,float depth){
    float4 z=FETCH(shadows,texel);
    return z.a==0.0f||depth<=unpack_z(z)?1.0f:0.0f;
}
float split_visibility(Params cfg,float3 q,IMAGE shadows,bool water,int split){
    if(any(abs(q.xy)>=1.0f)||q.z<=0.0f||q.z>=1.0f)return 1.0f;
    int grid=int(cfg.tiles.y);
    int2 origin=int2(split%grid,split/grid)*int(cfg.tiles.x);
    float2 uv=(q.xy*float2(0.5f,-0.5f)+0.5f)*cfg.tiles.x;
    int2 last=int2(cfg.tiles.xx)-1;
    int2 base=min(int2(uv),last);
    // The fog march already integrates along a ray. Water is a single
    // receiver and needs continuous coverage as the wave crosses texels.
    if(!water)return shadow_sample(shadows,origin+base,q.z);
    // Quadratic B-spline PCF. Compare packed depths before weighting
    // visibility, and never let a tap cross into the next atlas tile.
    float2 t=uv-floor(uv);
    float2 a=0.5f*(1.0f-t)*(1.0f-t);
    float2 c=0.5f*t*t;
    float2 b=1.0f-a-c;
    float3 wx=float3(a.x,b.x,c.x),wy=float3(a.y,b.y,c.y);
    float visibility=0.0f;
    for(int y=0;y<3;y++){
        for(int x=0;x<3;x++){
            int2 at=clamp(base+int2(x,y)-1,int2(0,0),last);
            visibility+=wx[x]*wy[y]*shadow_sample(shadows,origin+at,q.z);
        }
    }
    return visibility;
}
// A continuous receiver can straddle a camera split even though the
// entire shadow fits in the finer light projection. Follow actual atlas
// coverage instead. The guard reserves the complete nine-tap footprint.
// Only sample a second map at the boundary of usable light-space coverage.
float water_visibility(Params cfg,float3 p,IMAGE shadows){
    float guard=3.0f/cfg.tiles.x;
    // All splits use the same fractional transition. Recover it from
    // the final interval, whose start and end are both explicit.
    float width=cfg.transition.w/max(cfg.splits.w-cfg.splits.z,1e-6f);
    float visibility=0.0f;
    float remaining=1.0f;
    for(int i=0;i<4;i++){
        float3 q=TRANSFORM(cfg.projections[i],float4(p,1)).xyz;
        float margin=1.0f-max(abs(q.x),abs(q.y));
        if(i<3 && margin<=guard)continue;
        float weight=1.0f;
        if(i<3 && width>0.0f)weight=smoothstep(guard,guard+width,margin);
        visibility+=remaining*weight*split_visibility(cfg,q,shadows,true,i);
        if(weight>=1.0f)break;
        remaining*=1.0f-weight;
    }
    return visibility;
}
float sun_visibility(Params cfg,float3 p,IMAGE shadows,bool water){
    if(cfg.tiles.w==0.0f)return 1.0f;
    if(cfg.tiles.z<=0.0f)return split_visibility(cfg,TRANSFORM(cfg.shadow,float4(p,1)).xyz,shadows,water,0);
    if(water)return water_visibility(cfg,p,shadows);
    // Fog integrates many samples along the ray. Match the opaque
    // camera partitions and blend visibility across their overlap.
    float d=dot(cfg.forward,float4(p,1));
    int split=int(d>cfg.splits.x)+int(d>cfg.splits.y)+int(d>cfg.splits.z);
    float3 q=TRANSFORM(cfg.projections[split],float4(p,1)).xyz;
    float shadow=split_visibility(cfg,q,shadows,false,split);
    float end=cfg.splits[split],width=cfg.transition[split];
    if(split<3 && width>0.0f && d>end-width){
        float3 next=TRANSFORM(cfg.projections[split+1],float4(p,1)).xyz;
        shadow=MIX(shadow,split_visibility(cfg,next,shadows,false,split+1),smoothstep(end-width,end,d));
    }
    return shadow;
}
/* ENVIRONMENT */
float3 with_sun(Params cfg,float3 dir,float3 radiance){
    if(cfg.sky.y>0.0f && dir.y>=0.0f && cfg.light.y>0.0f){
        float radius=max(0.0005f,cfg.sky.w);
        float feather=0.5f/cfg.extent.y;
        float angle=length(dir-cfg.light.xyz);
        float disk=1.0f-smoothstep(radius-feather,radius+feather,angle);
        radiance+=cfg.energy.xyz*(disk/(3.14159265f*radius*radius));
    }
    return min(radiance,65504.0f);
}
float3 sky_at(Params cfg,IMAGE sky,float3 dir){
    return with_sun(cfg,dir,environment_at(sky,dir)*cfg.sky.z);
}
float3 cloud_background(Params cfg,IMAGE img,int2 p){
    float2 size=cloud_size(img);
    float2 at=(float2(p)+0.5f-cfg.extent.zw)*size/cfg.extent.xy-0.5f;
    int2 lo=int2(floor(at));
    float2 f=at-floor(at);
    int2 a=max(lo,int2(0,0)),b=min(lo+1,int2(size)-1);
    float3 top=MIX(FETCH(img,a).rgb,FETCH(img,int2(b.x,a.y)).rgb,f.x);
    float3 bottom=MIX(FETCH(img,int2(a.x,b.y)).rgb,FETCH(img,b).rgb,f.x);
    return MIX(top,bottom,f.y)*cfg.sky.z;
}
// Front-to-back single scattering in an exponential height field. The
// Henyey-Greenstein phase is evaluated toward the primary directional source.
float3 atmosphere(Params cfg,float3 world,float3 color,IMAGE shadows,float jitter){
    float3 ray=world-cfg.eye.xyz;
    float distance_to_eye=length(ray);
    float mu=dot(ray/max(distance_to_eye,1e-6f),cfg.light.xyz);
    float phase=0.84f/(12.56637f*pow(max(1.16f-0.8f*mu,0.01f),1.5f));
    float transmittance=1.0f;
    float3 fog=float3(0,0,0);
    float step_size=distance_to_eye/32.0f;
    for(int i=0;i<32;i++){
        float3 sample_p=cfg.eye.xyz+ray*((float(i)+jitter)/32.0f);
        float altitude=sample_p.y;
        float3 source=float3(0.32f,0.45f,0.62f)+phase*cfg.energy.xyz*sun_visibility(cfg,sample_p,shadows,false);
        float sigma=cfg.strength.w*exp(clamp(-altitude*0.24f,-12.0f,6.0f));
        float t=exp(-sigma*step_size);
        fog+=transmittance*(1.0f-t)*source;
        transmittance*=t;
    }
    return fog+color*transmittance;
}
/* OCEAN */
float4 scatter(int2 p,Params cfg,IMAGE img,IMAGE depth,IMAGE normals,IMAGE sky,IMAGE shadows,IMAGE waves,IMAGE mirror,IMAGE clouds){
    float4 c=FETCH(img,p);
    float4 z=FETCH(depth,p);
    if(cfg.sea.w>0.0f && cfg.eye.y>cfg.sea.x){
        float2 ndc=(float2(p)+0.5f)/cfg.extent.xy*float2(2,-2)+float2(-1,1);
        float4 h=TRANSFORM(cfg.inverse_camera,float4(ndc,0.5f,1));
        float3 ray=normalize(h.xyz-cfg.eye.xyz*h.w);
        if(ray.y<0.0f){
            float4 surface=water_view(p,cfg,ray,z,img,depth,normals,sky,shadows,waves,mirror);
            if(surface.a>0.0f)return surface;
        }
    }
    float3 behind=float3(0,0,0);
    if(cfg.sky.x>0.0f && c.a<1.0f){
        float2 ndc=(float2(p)+0.5f)/cfg.extent.xy*float2(2,-2)+float2(-1,1);
        float4 h=TRANSFORM(cfg.inverse_camera,float4(ndc,0.5f,1));
        float3 d=normalize(h.xyz-cfg.eye.xyz*h.w);
        float3 background=cfg.sky.y>1.5f ? with_sun(cfg,d,cloud_background(cfg,clouds,p)) : sky_at(cfg,sky,d);
        behind=background*(1.0f-c.a);
    }
    if(z.a==0.0f||c.a<=0.0f)return float4(c.rgb+behind,max(c.a,cfg.sky.x));
    float3 world=point_at(p,cfg,z);
    float3 v=normalize(cfg.eye.xyz-world);
    float4 surface=FETCH(normals,p);
    float3 n=normalize(surface.xyz*2.0f-1.0f);
    if(cfg.strength.y>0.0f&&surface.w<0.9f){
        float4 hit=trace_specular(cfg,img,depth,normals,world,reflect(-v,n),n);
        float f=0.04f+0.96f*pow(1.0f-saturate(dot(n,v)),5.0f);
        float smoothness=1.0f-surface.w;
        c.rgb=MIX(c.rgb,hit.rgb*c.a,f*smoothness*smoothness*hit.a*cfg.strength.y);
    }
    if(cfg.strength.w>0.0f){
        float seed=dot(float2(p),float2(0.06711056f,0.00583715f));
        float noise=52.982f*(seed-floor(seed));
        c.rgb=atmosphere(cfg,world,c.rgb/c.a,shadows,noise-floor(noise))*c.a;
    }
    return min(float4(c.rgb+behind,max(c.a,cfg.sky.x)),65504.0f);
}
/* LENS */
