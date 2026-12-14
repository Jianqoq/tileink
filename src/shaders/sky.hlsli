// Distances in km. The observer sits at sea level on a spherical planet.
// Single scattering with separate molecular and aerosol scale heights.
#define PI_SKY 3.14159265359f
struct Solar { float4 sun; float4 energy; float4 ground; };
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
        float2 column=optical+0.5f*h;
        optical+=h;
        float b=dot(p,sun);
        if(b<0.0f && dot(p,p)-b*b<6360.0f*6360.0f)continue;
        float path=exit_distance(p,sun);
        for(int j=0;j<8;j++){
            float u=float(j)*0.125f;
            float ds=(2.0f*u+0.125f)*0.125f*path;
            column+=density_at(p+sun*(u*u*path+0.5f*ds))*ds;
        }
        sum+=exp(-br*column.x-bm*column.y)*(pr*br*h.x+pm*bm*0.9f*h.y);
    }
    return min(MIX(ground,sum*s.energy.xyz,smoothstep(-0.05f,0.0f,ray.y)),65504.0f);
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
