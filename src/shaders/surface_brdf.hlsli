// Native forward shading for layered dielectric and metallic materials.
float3 unit_or(float3 v,float3 fallback) {
    float r=dot(v,v);
    return r>1e-18f ? v/sqrt(r) : fallback;
}
float3 encode_color(float3 c) {
    c=saturate(c);
    return BLEND(c*12.92f,1.055f*pow(c,float3(1,1,1)/2.4f)-0.055f,step(float3(1,1,1)*0.0031308f,c));
}
// Air / film / substrate. Approximate the spectrum at RGB wavelengths.
// The sign of the interface amplitudes retains the half-wave phase change.
float3 film(float3 f0,float nv,float ior,float thickness) {
    float ct=sqrt(saturate(1.0f-(1.0f-nv*nv)/(ior*ior)));
    float3 r=sqrt(min(f0,0.9999f));
    float3 substrate=(1.0f+r)/(1.0f-r);
    float3 cb=sqrt(saturate(1.0f-(1.0f-nv*nv)/(substrate*substrate)));
    float3 phase=cos((4.0f*PI_F*ior*thickness*ct)/float3(650,510,475));
    float3 result=float3(0,0,0);
    for (int k=0;k<2;k++) {
        float a=k==0 ? nv : 1.0f;
        float b=k==0 ? ior*ct : ior*nv/max(ct,1e-5f);
        float3 c=k==0 ? substrate*cb : substrate*nv/max(cb,1e-5f);
        float ab=(a-b)/max(a+b,1e-5f);
        float3 bc=(b-c)/max(b+c,1e-5f);
        float3 cross_term=2.0f*ab*bc*phase;
        result+=(ab*ab+bc*bc+cross_term)/max(1.0f+ab*ab*bc*bc+cross_term,1e-6f);
    }
    return saturate(result*0.5f);
}
struct Lobe {
    float3 f0,albedo,t,b;
    float ax,ay,weight;
    float3 coating;
    float3 multiple;
    float footprint;
};
// Kulla-Conty separable multiple-scattering lobe. Directional albedo E
// and Eavg are preintegrated for the same correlated Smith geometry term.
float2 ggx_energy(SAMPLE_IMAGE pixels,float mu,float rough) {
    float2 p=saturate(float2(mu,rough))*63.0f;
    int2 lo=int2(p), hi=min(lo+1,int2(63,63));
    float2 f=p-float2(lo);
    float4 a=READ(pixels,int2(lo.x+64*lo.y,0));
    float4 b=READ(pixels,int2(hi.x+64*lo.y,0));
    float4 c=READ(pixels,int2(lo.x+64*hi.y,0));
    float4 d=READ(pixels,int2(hi.x+64*hi.y,0));
    float4 e=BLEND(BLEND(a,b,f.x),BLEND(c,d,f.x),f.y);
    return (e.xz+256.0f*e.yw)/257.0f;
}
float3 surface_f(Lobe s,float vh) {
    float3 f=fresnel(s.f0,vh);
    if(s.coating.x>0.0f)
        f=BLEND(f,film(s.f0,vh,s.coating.y,s.coating.z),s.coating.x);
    return f*s.weight;
}
float projected_length(Lobe s,float3 d,float nd) {
    return length(float3(s.ax*dot(s.t,d),s.ay*dot(s.b,d),nd));
}
float3 ggx(Lobe s,float3 n,float3 v,float3 l,float nl,float nv) {
    // Integrate sub-pixel peaks over the projected half-vector footprint.
    // The reflected environment itself keeps the exact smooth limit.
    s.ax=max(s.ax,s.footprint);
    s.ay=max(s.ay,s.footprint);
    float3 h=unit_or(l+v,n);
    float3 q=float3(dot(s.t,h)/s.ax,dot(s.b,h)/s.ay,dot(n,h));
    float d=dot(q,q);
    float dist=1.0f/max(PI_F*s.ax*s.ay*d*d,1e-18f);
    float g=0.5f/max(nl*projected_length(s,v,nv)+nv*projected_length(s,l,nl),1e-6f);
    float3 f=surface_f(s,saturate(dot(v,h)));
    return nl*((1.0f-f)*s.albedo/PI_F+dist*g*f);
}
// Packed linear panorama levels. Filter in the local rectangle, wrapping
// across longitude without touching the neighbouring irradiance or DFG tile.
float3 panorama(SAMPLE_IMAGE sky,float3 d,int width,int2 origin) {
    float lon=abs(d.x)+abs(d.z)>1e-7f?atan2(d.z,d.x):0.0f;
    float2 uv=float2(lon*(0.5f/PI_F)+0.5f,acos(clamp(d.y,-1.0f,1.0f))/PI_F);
    float2 p=uv*float2(width,width/2)-0.5f;
    int2 lo=int2(floor(p));
    int x0=(lo.x+width)%width,x1=(x0+1)%width;
    int y0=max(lo.y,0),y1=min(lo.y+1,width/2-1);
    float2 f=p-floor(p);
    return BLEND(BLEND(READ(sky,origin+int2(x0,y0)).rgb,READ(sky,origin+int2(x1,y0)).rgb,f.x),
                 BLEND(READ(sky,origin+int2(x0,y1)).rgb,READ(sky,origin+int2(x1,y1)).rgb,f.x),f.y);
}
float3 filtered_sky(SAMPLE_IMAGE sky,float3 d,float rough) {
    if(rough<0.0f)return environment(sky,d);
    float level=saturate(rough)*5.0f;
    int a=int(512u>>uint(level)),b=max(16,a/2);
    return BLEND(panorama(sky,d,a,int2(0,512-a)),panorama(sky,d,b,int2(0,512-b)),level-floor(level));
}
float2 split_brdf(SAMPLE_IMAGE sky,float nv,float rough){
    float2 p=clamp(float2(nv,rough)*64.0f-0.5f,0.0f,63.0f);
    int2 a=int2(p)+int2(320,256),b=min(a+1,int2(383,319));
    float2 f=p-floor(p);
    return BLEND(BLEND(READ(sky,a).xy,READ(sky,int2(b.x,a.y)).xy,f.x),
                 BLEND(READ(sky,int2(a.x,b.y)).xy,READ(sky,b).xy,f.x),f.y);
}
float3 sky_light(SAMPLE_IMAGE sky,SAMPLE_IMAGE pixels,Lobe s,float3 n,float3 v,float nv,uint count,float rough,bool prepared) {
    if(prepared) {
        float3 diffuse=panorama(sky,n,64,int2(256,256));
        float3 reflected=filtered_sky(sky,reflect(-v,n),rough);
        float2 ab=split_brdf(sky,nv,rough);
        float3 specular=surface_f(s,1.0f)*ab.x+s.weight*ab.y;
        float missing=1.0f-ggx_energy(pixels,nv,rough).y;
        return diffuse*(s.albedo*(1.0f-surface_f(s,nv))+s.multiple*missing)+reflected*specular;
    }
    float3 sum=float3(0,0,0);
    for(uint i=0;i<count;i++) {
        float u=(float(i)+0.5f)/float(count);
        float p=2.0f*PI_F*float(REVERSE_BITS(i))*2.32830643654e-10f;
        float3 tx=s.t*cos(p),by=s.b*sin(p);
        float3 d=n*sqrt(1.0f-u)+(tx+by)*sqrt(u);
        float missing=1.0f-ggx_energy(pixels,dot(n,d),rough).x;
        sum+=environment(sky,d)*(s.albedo*(1.0f-surface_f(s,dot(v,normalize(v+d))))+s.multiple*missing);
        float3 h=normalize(n*sqrt(1.0f-u)+(tx*s.ax+by*s.ay)*sqrt(u));
        float vh=dot(v,h);
        float3 l=2.0f*vh*h-v;
        float nl=dot(n,l);
        if(nl>0.0f && vh>0.0f) {
            float den=nl*projected_length(s,v,nv)+nv*projected_length(s,l,nl);
            float weight=2.0f*vh*nl/max(dot(n,h)*den,1e-7f);
            sum+=environment(sky,l)*surface_f(s,vh)*weight;
        }
    }
    return sum/float(count);
}
// Charlie distribution and Neubelt visibility for the cloth layer.
float cloth(float rough,float nh,float nv,float nl) {
    float inv=1.0f/max(rough*rough,0.001f);
    float d=(2.0f+inv)*pow(saturate(1.0f-nh*nh),0.5f*inv)/(2.0f*PI_F);
    return d*nl/max(4.0f*(nl+nv-nl*nv),1e-5f);
}
// The background pass writes logarithmically compressed opaque radiance.
// Rays leaving the screen, or crossing holes, see the environment.
float3 refracted(SAMPLE_IMAGE bg,SAMPLE_IMAGE sky,float4x4 projection,float3 world,float3 ray,
                 float distance,float env,float rough,bool prepared) {
    float4 q=TRANSFORM(projection,float4(world+ray*distance,1));
    float2 uv=q.xy/max(q.w,1e-6f)*float2(0.5f,-0.5f)+0.5f;
    float3 fallback=filtered_sky(sky,ray,prepared?rough:-1.0f)*env;
    if(q.w<=0.0f||any(uv<0.0f)||any(uv>=1.0f))return fallback;
    int2 size=int2(dimensions(bg));
    float2 pos=uv*float2(size);
    float3 sum=float3(0,0,0);
    for(int i=0;i<5;i++) {
        float2 shift=i==0?float2(0,0):float2((i&1)==0?1:-1,i<3?1:-1);
        int2 id=clamp(int2(pos+shift*rough*rough*6.0f),int2(0,0),size-1);
        float4 d=READ(bg,id);
        sum+=d.a>0.0f?exp2(16.0f*d.rgb)-1.0f:fallback;
    }
    return sum*0.2f;
}
