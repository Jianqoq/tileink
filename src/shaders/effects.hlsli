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
// Analytic cosine integral over a visible horizon arc in one slice.
float arc(float h,float n){
    return 0.25f*(cos(n)-cos(2.0f*h-n)+2.0f*h*sin(n));
}
float visibility(int2 p,Params cfg,IMAGE depth,float3 world,float3 n,float3 eye,float4 z){
    float radius=cfg.strength.x;
    float3 pixel_x=point_at(p+int2(1,0),cfg,z)-world;
    float3 pixel_y=point_at(p+int2(0,1),cfg,z)-world;
    float reach=clamp(radius/max(length(pixel_x),1e-7f),1.0f,96.0f);
    float sum=0.0f,full=0.0f;
    for(int slice=0;slice<4;slice++){
        float a=float(slice)*0.785398163f;
        float2 axis=float2(cos(a),sin(a));
        float3 along=pixel_x*axis.x+pixel_y*axis.y;
        float3 side=normalize(along-eye*dot(along,eye));
        float2 projected=float2(dot(n,eye),dot(n,side));
        float weight=length(projected);
        if(weight<0.0001f)continue;
        float angle=atan2(projected.y,max(projected.x,0.00001f));
        for(int k=0;k<2;k++){
            float sign_k=k==0?-1.0f:1.0f;
            float tilt=sign_k*angle;
            float limit=1.570796327f+tilt;
            float horizon=cos(limit);
            for(int i=1;i<=6;i++){
                float t=float(i)/6.0f;
                int2 q=p+int2(round(axis*sign_k*(1.0f+t*t*(reach-1.0f))));
                if(outside(q,cfg))break;
                float4 sample_z=FETCH(depth,q);
                if(sample_z.a==0.0f)continue;
                float3 d=point_at(q,cfg,sample_z)-world;
                float dist=length(d);
                if(dist<1e-6f||dist>=radius)continue;
                float fade=1.0f-smoothstep(0.4f*radius,radius,dist);
                float h=dot(d,eye)/dist-0.025f;
                horizon=max(horizon,MIX(cos(limit),h,fade));
            }
            sum+=weight*arc(acos(clamp(horizon,-1.0f,1.0f)),tilt);
            full+=weight*arc(limit,tilt);
        }
    }
    return full>0.0001f?saturate(sum/full):1.0f;
}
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
// Front-to-back single scattering in an exponential height field. The
// Henyey-Greenstein phase is evaluated toward the primary directional source.
float3 atmosphere(Params cfg,float3 world,float3 color){
    float3 ray=world-cfg.eye.xyz;
    float distance_to_eye=length(ray);
    float mu=dot(ray/max(distance_to_eye,1e-6f),cfg.light.xyz);
    float phase=0.84f/(12.56637f*pow(max(1.16f-0.8f*mu,0.01f),1.5f));
    float3 source=float3(0.32f,0.45f,0.62f)+phase*cfg.energy.xyz;
    float transmittance=1.0f;
    float3 fog=float3(0,0,0);
    float step_size=distance_to_eye/12.0f;
    for(int i=0;i<12;i++){
        float altitude=cfg.eye.y+ray.y*((float(i)+0.5f)/12.0f);
        float sigma=cfg.strength.w*exp(clamp(-altitude*0.24f,-12.0f,6.0f));
        float t=exp(-sigma*step_size);
        fog+=transmittance*(1.0f-t)*source;
        transmittance*=t;
    }
    return fog+color*transmittance;
}
float4 scatter(int2 p,Params cfg,IMAGE img,IMAGE depth,IMAGE normals){
    float4 c=FETCH(img,p);
    float4 z=FETCH(depth,p);
    if(z.a==0.0f||c.a<=0.0f)return c;
    float3 world=point_at(p,cfg,z);
    float3 v=normalize(cfg.eye.xyz-world);
    float4 surface=FETCH(normals,p);
    float3 n=normalize(surface.xyz*2.0f-1.0f);
    if(cfg.strength.x>0.0f)c.rgb*=visibility(p,cfg,depth,world,n,v,z);
    if(cfg.strength.y>0.0f&&surface.w<0.9f){
        float4 hit=trace_specular(cfg,img,depth,normals,world,reflect(-v,n),n);
        float f=0.04f+0.96f*pow(1.0f-saturate(dot(n,v)),5.0f);
        float smoothness=1.0f-surface.w;
        c.rgb=MIX(c.rgb,hit.rgb*c.a,f*smoothness*smoothness*hit.a*cfg.strength.y);
    }
    if(cfg.strength.w>0.0f)c.rgb=atmosphere(cfg,world,c.rgb/c.a)*c.a;
    return min(c,65504.0f);
}
/* LENS */
