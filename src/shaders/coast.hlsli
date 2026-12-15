// The fourth tile is NOT periodic. Build signed bed depth and distance
// from the union of authored banks. Camera depth is never a foam source.
// Semi-Lagrangian backtrace in world coordinates. Never sample the
// opposite edge of the patch after a grid shift or teleport.
float4 gather_local(IMAGE prev,float2 st,int row){
    if(any(st<0.0f)||any(st>=255.0f))return float4(0,0,0,0);
    int2 q=int2(floor(st))+int2(0,row);
    float2 f=st-floor(st);
    return MIX(MIX(FETCH(prev,q),FETCH(prev,q+int2(1,0)),f.x),
               MIX(FETCH(prev,q+int2(0,1)),FETCH(prev,q+int2(1,1)),f.x),f.y);
}
float4 coast_cell(IMAGE field,IMAGE previous,uint2 p,Wind cfg){
    float2 pos=cfg.grid.xy+float2(p)*cfg.grid.z;
    float4 bathy=bed_at(pos,cfg);
    float depth=bathy.x,dist=bathy.y;
    float2 axis=bathy.zw;
    int2 cell=int2(floor(pos*8.0f))&int2(255,255);
    float4 wave=FETCH(field,cell+int2(0,256));
    float2 flow=cfg.flow.xy;
    float2 drift=cfg.spectrum.zw*cfg.flow.z;
    float incoming=max(0.0f,-dot(axis,flow+drift*0.21f));
    float wet=smoothstep(-0.45f,0.0f,dist+wave.x);
    float shore=wet*(1.0f-smoothstep(0.0f,1.65f,dist))*
                (1.0f-smoothstep(0.02f,1.35f,depth+wave.x));
    float foam=shore*smoothstep(0.04f,1.1f,0.065f*cfg.flow.z+incoming);
    float2 spread=float2(0,0);
    for(int j=0;j<4;j++){
        float4 boat=cfg.boats[j];
        if(dot(boat.zw,boat.zw)==0.0f)continue;
        float2 rel=boat.zw-flow;
        float speed=length(rel);
        if(speed<0.2f)continue;
        float2 dir=rel/speed;
        float2 offset=boat.xy-pos;
        float along=dot(offset,dir);
        // Inject only at the shoulders of the displaced water, not
        // throughout a widening cone. The trailing arms form by transport.
        float2 tangent=float2(-dir.y,dir.x);
        float lateral=dot(-offset,tangent);
        float side=abs(lateral);
        float power=smoothstep(0.2f,6.0f,speed);
        float a=along-0.36f;
        float r=(side-0.79f)*2.9f;
        float bow=exp(-r*r-1.7f*a*a);
        float wash=exp(-2.4f*side*side-1.3f*a*a);
        foam=max(foam,power*(0.85f*bow+0.13f*wash));
        float jet=smoothstep(-1.0f,0.25f,along)*exp(-0.085f*side*side-max(0.0f,along)*0.105f);
        spread+=tangent*clamp(lateral*2.0f,-1.0f,1.0f)*jet*min(4.0f,speed*0.26f);
    }
    if(depth>0.0f)foam=max(foam,disturbance(pos,cfg.grid.w+wave.x,cfg).y);
    float dt=cfg.flow.w;
    float prior=0.0f;
    if(dt>0.0f && depth>-0.25f){
        float4 old=FETCH(previous,int2(0,1024));
        float2 velocity=flow+spread+0.026f*drift+wave.zw*cfg.spectrum.y;
        if(cfg.state.z>0.0f){
            float4 shallow=old_shallow(previous,int2(round((pos-old.xy)/old.z)));
            prior=shallow.x;
            velocity+=shallow.yz/max(shallow.w,0.12f);
            foam=max(foam,saturate(length(shallow.yz)*0.52f/max(shallow.w,0.3f)));
        }
        float2 st=(pos-velocity*dt-old.xy)/old.z;
        float center=gather_local(previous,st,768).x;
        float blur=gather_local(previous,st+float2(1,0),768).x+
                   gather_local(previous,st-float2(1,0),768).x+
                   gather_local(previous,st+float2(0,1),768).x+
                   gather_local(previous,st-float2(0,1),768).x;
        float diffuse=min(0.24f,0.052f*dt/(old.z*old.z));
        float trail=(center+diffuse*(blur-4.0f*center))*exp(-dt*0.83f);
        foam=max(foam,trail);
    }
    return float4(saturate(foam),depth,dist,prior);
}
// Read the newly transformed amplitudes, plus the last complete SWE
// field. Avoid reading UAVs being written by another group this dispatch.
float4 contact_sample(IMAGE field,IMAGE previous,Wind cfg,int i){
    if(i>=int(cfg.state.w)||cfg.contacts[i*2].z<=0.0f)return float4(0,0,0,0);
    float2 pos=cfg.contacts[i*2].xy;
    float level=cfg.grid.w;
    for(int k=0;k<2;k++){
        float2 st=pos*(k==0?1.0f:8.0f);
        int2 p=int2(floor(st));
        float2 f=st-floor(st);
        level+=MIX(MIX(displacement(field,p,256*k).y,displacement(field,p+int2(1,0),256*k).y,f.x),
                   MIX(displacement(field,p+int2(0,1),256*k).y,displacement(field,p+1,256*k).y,f.x),f.y);
    }
    if(cfg.flow.w<=0.0f)return float4(level,cfg.flow.xy,0);
    float4 grid=FETCH(previous,int2(0,1024));
    float2 st=(pos-grid.xy)/grid.z;
    float4 prior=gather_local(previous,st,1281);
    return float4(level+prior.x,cfg.flow.xy+prior.yz/max(prior.w,0.12f),gather_local(previous,st,768).x);
}
float4 sea_tile(IMAGE field,IMAGE previous,uint2 p,Wind cfg){
    if(p.y<768u)return surface_wave(field,p);
    if(p.y==1024u){
        if(p.x>=4u && p.x<8u)return contact_sample(field,previous,cfg,int(p.x)-4);
        if(p.x==2u)return cfg.exposure;
        if(p.x==3u)return cfg.state;
        if(p.x==1u)return float4(cfg.flow.xy+cfg.spectrum.zw*(0.026f*cfg.flow.z),cfg.state.x,0);
        return cfg.grid;
    }
    if(p.y>=1281u)return shallow_cell(field,previous,p-uint2(0,1281),cfg);
    if(p.y>1024u){
        if(cfg.flow.w==0.0f)return float4(0,0,0,0);
        int2 q=int2(p)-int2(0,1025);
        float a=FETCH(previous,q).x,b=FETCH(previous,q+int2(0,256)).x;
        // Linear orbital velocity at the peak frequency. Keep drift
        // separate from vertical transport of the two measured bands.
        float orbital=cfg.spectrum.y*0.5f*(a+FETCH(field,q).x);
        return float4(a,b,-cfg.flow.w*(cfg.flow.xy+cfg.spectrum.zw*orbital));
    }
    return coast_cell(field,previous,p-uint2(0,768),cfg);
}
