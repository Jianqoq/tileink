// Distances in km. The observer sits at sea level on a spherical planet.
// Separate molecular and aerosol scale heights with a bounded isotropic
// second-scatter approximation. No precomputed climate-dependent LUT.
#define PI_SKY 3.14159265359f
struct Solar { float4 sun; float4 energy; float4 ground; float4 clouds; float4 drift; };
float3 sky_direction(uint2 p,uint w){
    float2 a=(float2(p)+0.5f)*(2.0f*PI_SKY/float(w));
    return float3(-sin(a.y)*cos(a.x),cos(a.y),-sin(a.y)*sin(a.x));
}
float2 density_at(float3 pos){
    return exp(max(length(pos)-6360.0f,0.0f)*float2(-0.125f,-0.83333333f));
}
float exit_distance(float3 pos,float3 ray){
    float y=dot(pos,ray);
    return sqrt(max(0.0f,y*y+6420.0f*6420.0f-dot(pos,pos)))-y;
}
// Trilinear value noise with integer-domain hashing. Advection is in
// world kilometres so a stationary clock produces a stable environment.
float cloud_hash(int3 cell){
    uint v=uint(cell.x)*1597334677u+uint(cell.y)*3812015801u+uint(cell.z)*2798796415u;
    v=(v^(v>>16u))*2246822519u;
    return float(v^(v>>13u))*(1.0f/4294967296.0f);
}
float cloud_field(float3 p){
    int3 cell=int3(floor(p));
    float3 u=p-floor(p);
    u=u*u*(3.0f-2.0f*u);
    float n=0.0f;
    for(int i=0;i<8;i++){
        int3 c=int3(i&1,(i>>1)&1,i>>2);
        float3 w=1.0f-abs(float3(c)-u);
        n+=w.x*w.y*w.z*cloud_hash(cell+c);
    }
    return n;
}
float density_cloud(Solar s,float3 p){
    float h=(length(p)-6360.0f-s.clouds.y)/s.clouds.z;
    if(h<=0.0f||h>=1.0f)return 0.0f;
    float3 q=(p-float3(s.drift.x,6360.0f,s.drift.y))*0.38f;
    float n=0.62f*cloud_field(q)+0.26f*cloud_field(q*2.15f)+0.12f*cloud_field(q*5.6f);
    float cover=smoothstep(1.0f-s.clouds.x,1.22f-s.clouds.x,n);
    return s.clouds.w*cover*smoothstep(0.0f,0.18f,h)*(1.0f-smoothstep(0.55f,1.0f,h));
}
float shell_distance(float mu,float height){
    float y=6360.0f*mu;
    // Rationalize the near root to retain thin layers above the observer.
    float h=height*(12720.0f+height);
    return h/max(sqrt(y*y+h)+y,1.e-6f);
}
float3 integrate_clouds(Solar s,float3 ray,float3 sky){
    if(s.clouds.x<=0.0f||s.clouds.w<=0.0f||ray.y<=0.0f)return sky;
    float t=shell_distance(ray.y,s.clouds.y);
    // Near the horizon a fixed number of samples steps over whole noise
    // cells. Limit the interval to a quarter of the finest 470 m cell.
    // Fractional last segments keep the sample lattice continuous in angle.
    float span=shell_distance(ray.y,s.clouds.y+s.clouds.z)-t;
    float dt=clamp(0.115f,span/128.0f,span/24.0f);
    float mu=clamp(dot(s.sun.xyz,ray),-1.0f,1.0f);
    float phase=0.64f/(4.0f*PI_SKY*pow(1.36f-1.2f*mu,1.5f));
    float tau=1.0f;
    float3 scatter=float3(0,0,0);
    float daylight=smoothstep(-0.05f,0.1f,s.sun.y);
    float3 ambient=sky*0.45f+s.energy.xyz*(0.024f*max(0.0f,s.sun.y));
    for(int i=0;i<128;i++){
        float offset=float(i)*dt;
        float step_len=min(dt,span-offset);
        if(step_len<=0.0f)break;
        float3 p=float3(0,6360,0)+ray*(t+offset+0.5f*step_len);
        float rho=density_cloud(s,p);
        if(rho<=0.0f)continue;
        float optical=0.0f;
        if(daylight>0.0f){
            // Follow the sun to the spherical cloud top. A fixed distance
            // leaked light at low angles and wasted taps above the layer.
            float r=length(p);
            float h=max(0.0f,6360.0f+s.clouds.y+s.clouds.z-r);
            float b=dot(p,s.sun.xyz);
            float chord=h*(2.0f*r+h);
            float root=sqrt(b*b+chord);
            float path=b>0.0f?chord/max(root+b,1.e-6f):root-b;
            float ds=min(path,4.0f*s.clouds.z)/6.0f;
            for(int j=0;j<6;j++)optical+=ds*density_cloud(s,p+s.sun.xyz*(float(j)+0.5f)*ds);
        }
        // Approximate forward escape and a broader second scattering
        // lobe through optically thick regions, using the same sun march.
        float direct=exp(-optical);
        float diffuse=(1.0f-direct)*exp(-0.35f*optical)/(4.0f*PI_SKY);
        float3 radiance=ambient+s.energy.xyz*((phase*direct+0.48f*diffuse)*daylight);
        float transmit=exp(-rho*step_len);
        scatter+=tau*(1.0f-transmit)*radiance;
        tau*=transmit;
        if(tau<0.005f)break;
    }
    return MIX(sky,scatter+tau*sky,smoothstep(0.0f,0.08f,ray.y));
}
float3 inscatter(Solar s,float3 ray){
    float3 sun=s.sun.xyz;
    float3 br=float3(0.0058f,0.0135f,0.0331f);
    float bm=0.005f*s.sun.w;
    float3 ground=s.ground.rgb*(0.025f+max(0.0f,sun.y)/PI_SKY)*s.energy.xyz;
    if(ray.y < -0.05f)return ground;
    float mu=clamp(dot(ray,sun),-1.0f,1.0f);
    float pr=(3.0f/(16.0f*PI_SKY))*(1.0f+mu*mu);
    float pm=0.3916f/(4.0f*PI_SKY*pow(1.6084f-1.56f*mu,1.5f));
    float3 eye=float3(0,6360,0);
    float3 d=normalize(float3(ray.x,max(0.0f,ray.y),ray.z));
    float far_t=exit_distance(eye,d);
    float2 optical=float2(0,0);
    float3 sum=float3(0,0,0);
    for(int i=0;i<20;i++){
        float t=float(i)/20.0f;
        float dt=(2.0f*t+0.05f)*0.05f*far_t;
        float3 p=eye+d*(t*t*far_t+0.5f*dt);
        float2 h=density_at(p)*dt;
        // Analytic mean transmission within this piecewise-constant segment.
        // Using the midpoint alone loses light in optically thick segments.
        float3 extinction=br*h.x+bm*h.y;
        float3 mean=(1.0f-exp(-extinction))/max(extinction,float3(1.e-5f,1.e-5f,1.e-5f));
        mean=MIX(1.0f-0.5f*extinction,mean,step(float3(0.002f,0.002f,0.002f),extinction));
        float2 column=optical;
        optical+=h;
        float b=dot(p,sun);
        if(b<0.0f && dot(p,p)-b*b<6360.0f*6360.0f)continue;
        float path=exit_distance(p,sun);
        for(int j=0;j<8;j++){
            float u=float(j)*0.125f;
            float ds=(2.0f*u+0.125f)*0.125f*path;
            column+=density_at(p+sun*(u*u*path+0.5f*ds))*ds;
        }
        sum+=mean*exp(-br*column.x-bm*column.y)*(pr*br*h.x+pm*bm*0.9f*h.y);
    }
    float3 scattered=1.0f-exp(-br*optical.x-bm*optical.y);
    float daylight=smoothstep(-0.08f,0.18f,sun.y);
    float3 secondary=scattered*(sum+ground/max(s.energy.xyz,float3(1e-5f,1e-5f,1e-5f)))*(0.14f*daylight);
    float3 sky=MIX(ground,(sum+secondary)*s.energy.xyz,smoothstep(-0.05f,0.0f,ray.y));
    return min(integrate_clouds(s,ray,sky),65504.0f);
}
float3 sky_lookup(IMAGE img,float3 d){
    float a=abs(d.x)+abs(d.z)>1e-6f?atan2(d.z,d.x):0.0f;
    float2 p=float2(a+PI_SKY,acos(clamp(d.y,-1.0f,1.0f)))*(256.0f/PI_SKY)-0.5f;
    int2 b=int2(floor(p));
    int l=(b.x+512)%512,r=(l+1)%512;
    int t=max(b.y,0),u=min(b.y+1,255);
    float2 f=p-floor(p);
    return MIX(MIX(FETCH(img,int2(l,t)).rgb,FETCH(img,int2(r,t)).rgb,f.x),
               MIX(FETCH(img,int2(l,u)).rgb,FETCH(img,int2(r,u)).rgb,f.x),f.y);
}
// Cosine diffuse, importance-sampled GGX lobes and correlated Smith BRDF
// use exactly the same packing as EnvironmentMap::integrate.
float4 convolve_sky(IMAGE img,uint2 p){
    if(p.y<256u)return FETCH(img,p);
    bool diffuse=p.x>=256u && p.x<320u && p.y<288u;
    bool lut=p.x>=320u && p.x<384u && p.y<320u;
    uint level=p.y<384u?1u:p.y<448u?2u:p.y<480u?3u:p.y<496u?4u:5u;
    uint w=512u>>level;
    uint2 local_px=p-uint2(0,512u-w);
    if(diffuse){ w=64u; local_px=p-uint2(256,256); }
    if(lut){w=64u; local_px=p-uint2(320,256);}
    if(local_px.x>=w || (!lut && local_px.y>=w/2u))return float4(0,0,0,0);
    float3 n=sky_direction(local_px,w);
    float3 tangent=normalize(cross(abs(n.y)>0.999f?float3(1,0,0):float3(0,1,0),n));
    float3 bitangent=cross(n,tangent);
    float r=lut?(float(local_px.y)+0.5f)/64.0f:float(level)/5.0f;
    float a2=r*r*r*r;
    float nv=(float(local_px.x)+0.5f)/64.0f;
    float3 sum=float3(0,0,0);
    float weight=0.0f;
    for(uint i=0u;i<128u;i++){
        float u=(float(i)+0.5f)/128.0f;
        float phi=(2.0f*PI_SKY/4294967296.0f)*float(REVERSE_BITS(i));
        float z=diffuse?sqrt(1.0f-u):sqrt((1.0f-u)/(1.0f+(a2-1.0f)*u));
        float2 disk=sqrt(max(0.0f,1.0f-z*z))*float2(cos(phi),sin(phi));
        if(lut){
            float vh=max(0.0f,sqrt(1.0f-nv*nv)*disk.x+nv*z);
            float nl=2.0f*vh*z-nv;
            if(nl>0.0f){
                float g=2.0f*nl*vh/(z*(nl*sqrt(nv*nv*(1.0f-a2)+a2)+nv*sqrt(nl*nl*(1.0f-a2)+a2)));
                float f=pow(1.0f-saturate(vh),5.0f);
                sum.xy+=float2(1.0f-f,f)*g;
            }
            weight+=1.0f;
        } else {
            float3 dir=tangent*disk.x+bitangent*disk.y+n*z;
            if(!diffuse)dir=dir*(2.0f*z)-n;
            float wgt=diffuse?1.0f:saturate(dot(dir,n));
            if(wgt>0.0f)sum+=sky_lookup(img,dir)*wgt;
            weight+=wgt;
        }
    }
    return float4(sum/max(0.00001f,weight),1);
}

// Screen-aligned rays use the unjittered camera basis. Convolution and
// reflections retain the original spherical map and its own resolution.
struct CloudView { Solar solar; float4 across; float4 up; float4 forward; float4 extent; };
float4 visible_radiance(CloudView cfg,uint2 p){
    float2 ndc=(float2(p)+0.5f)/cfg.extent.xy*float2(2,-2)+float2(-1,1);
    float3 ray=normalize(cfg.forward.xyz+ndc.x*cfg.across.xyz+ndc.y*cfg.up.xyz);
    return float4(inscatter(cfg.solar,ray),1);
}
