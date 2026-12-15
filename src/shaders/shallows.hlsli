// Linearized shallow-water equations on a staggered grid. The unknowns
// are height anomaly, east and north volume flux, and still water depth.
// Solve only the local perturbation. The spectral far field stays periodic.
float4 bed_at(float2 pos,Wind cfg){
    float depth=64.0f,dist=64.0f;
    float2 axis=float2(0,0);
    for(int i=0;i<8;i++){
        float4 b=cfg.banks[i];
        if(b.z<=0.0f)continue;
        float2 v=pos-b.xy;
        float len=length(v);
        float d=len-b.z+cfg.grid.w/b.w;
        depth=min(depth,d*b.w);
        if(d<dist){dist=d;axis=v/max(0.0001f,len);}
    }
    return float4(depth,dist,axis);
}
float4 old_shallow(IMAGE previous,int2 q){
    if(any(q<0)||any(q>=256))return float4(0,0,0,0);
    return FETCH(previous,q+int2(0,1281));
}
// The same face flux is evaluated on both sides of an internal face.
// A dry neighbor makes the flux exactly zero even on variable bathymetry.
float face_flux(float4 a,float4 b,float q,float ratio,float damp,float cap){
    float depth=min(min(a.w,b.w),cap);
    if(depth<=0.0f)return 0.0f;
    return clamp(q*damp-9.81f*ratio*depth*(b.x-a.x),-depth*2.5f,depth*2.5f);
}
// A compact pressure impulse for the displaced column and a dipole
// for horizontal transport. Both kernels integrate to zero on open water.
// The second channel is turbulent power at the edge, for foam emission.
float2 disturbance(float2 pos,float height,Wind cfg){
    float2 power=float2(0,0);
    for(int i=0;i<int(cfg.state.w);i++){
        float4 body=cfg.contacts[i*2],v=cfg.contacts[i*2+1];
        if(body.z<=0.0f)continue;
        float immersion=saturate((height-body.w)/body.z);
        float radius=max(body.z,0.8f*cfg.grid.z);
        float2 d=(pos-body.xy)/radius;
        float r=dot(d,d);
        if(r>9.0f)continue;
        float2 relative=v.xz-cfg.flow.xy;
        float power_scale=immersion*(v.w>0.0f?v.w:1.0f)*exp(-r);
        power.x+=power_scale*((1.0f-r)*v.y+0.12f*dot(relative,d));
        power.y+=power_scale*r*(0.13f*length(relative)+0.45f*abs(v.y));
    }
    return power;
}
float4 shallow_cell(IMAGE field,IMAGE previous,uint2 cell,Wind cfg){
    if(cfg.state.z==0.0f)return float4(0,0,0,0);
    float2 pos=cfg.grid.xy+float2(cell)*cfg.grid.z;
    float depth=bed_at(pos,cfg).x;
    if(depth<=0.0f)return float4(0,0,0,0);
    float dt=cfg.flow.w;
    depth=min(depth,4.0f);
    if(dt<=0.0f)return float4(0,0,0,depth);
    float4 grid=FETCH(previous,int2(0,1024));
    int2 q=int2(round((pos-grid.xy)/grid.z));
    float4 a=old_shallow(previous,q);
    float4 e=old_shallow(previous,q+int2(1,0));
    float4 w=old_shallow(previous,q-int2(1,0));
    float4 n=old_shallow(previous,q+int2(0,1));
    float4 s=old_shallow(previous,q-int2(0,1));
    float ratio=dt/grid.z;
    // Bound the numerical wave speed on long frames (2D CFL < 1).
    float cap=0.42f/(9.81f*ratio*ratio);
    float damp=exp(-dt*0.75f);
    float east=face_flux(a,e,a.y,ratio,damp,cap);
    float west=face_flux(w,a,w.y,ratio,damp,cap);
    float north=face_flux(a,n,a.z,ratio,damp,cap);
    float south=face_flux(s,a,s.z,ratio,damp,cap);
    float eta=a.x-ratio*(east-west+north-south);
    // Couple incoming spectral height at the shoaling zone. A constant
    // free surface remains a fixed point in the absence of wave forcing.
    int2 u=int2(floor(pos))&int2(255,255);
    int2 v=int2(floor(pos*8.0f))&int2(255,255);
    float incident=FETCH(field,u).x+FETCH(field,v+int2(0,256)).x;
    float bank=1.0f-smoothstep(1.0f,4.0f,depth);
    eta+=dt*clamp(disturbance(pos,cfg.grid.w+incident+a.x,cfg).x,-2.0f,2.0f);
    eta+=dt*bank*(incident-eta)*4.0f;
    float2 edge=min(float2(cell),255.0f-float2(cell));
    float sponge=exp(-dt*(0.32f+12.0f*(1.0f-smoothstep(0.0f,18.0f,min(edge.x,edge.y)))));
    return float4(clamp(eta,-min(0.48f,depth),0.48f)*sponge,east*sponge,north*sponge,depth);
}
