// Local fields use clamped interpolation and a four-cell border fade.
// No wrapping is permitted between the opposite shores of the tile.
float4 local_water(IMAGE field,float2 xz,int row){
    float4 grid=FETCH(field,int2(0,1024));
    float2 st=(xz-grid.xy)/grid.z;
    float2 edge=min(st,255.0f-st);
    float fade=smoothstep(0.0f,4.0f,min(edge.x,edge.y));
    if(fade<=0.0f)return float4(0,0,0,0);
    int2 q=int2(floor(st))+int2(0,row);
    float2 f=st-floor(st);
    return fade*MIX(MIX(FETCH(field,q),FETCH(field,q+int2(1,0)),f.x),
                    MIX(FETCH(field,q+int2(0,1)),FETCH(field,q+int2(1,1)),f.x),f.y);
}
float shallow_height(IMAGE field,float2 xz){
    return local_water(field,xz,1281).x;
}
#define AIR_TO_WATER (1.0f/1.333f)
float air_water_fresnel(float nv){
    float eta=AIR_TO_WATER;
    float ct=sqrt(1.0f-eta*eta*(1.0f-nv*nv));
    float rs=(eta*nv-ct)/(eta*nv+ct),rp=(nv-eta*ct)/(nv+eta*ct);
    return 0.5f*(rs*rs+rp*rp);
}
float3 water_albedo(float foam){
    return MIX(float3(0.006f,0.095f,0.112f),float3(0.8f,0.8f,0.8f),foam);
}
// Two overlapping material coordinates advect the fine pattern without
// stretching indefinitely. Fade each octave towards its mean as it minifies.
float bubble_hash(int2 p){
    uint h=uint(p.x)*0x8da6b343u^uint(p.y)*0xd8163841u;
    h^=h>>16;h*=0x7feb352du;h^=h>>15;
    return float(h>>8)*(1.0f/16777216.0f);
}
float bubble_noise(float2 p){
    int2 i=int2(floor(p));
    float2 f=p-floor(p);
    f=f*f*(3.0f-2.0f*f);
    return MIX(MIX(bubble_hash(i),bubble_hash(i+int2(1,0)),f.x),
               MIX(bubble_hash(i+int2(0,1)),bubble_hash(i+1),f.x),f.y);
}
float foam_pattern(float2 p,float width){
    float a=bubble_noise(p*3.2f);
    float b=bubble_noise(p*9.0f+3.0f*a);
    float c=bubble_noise(p*26.0f+2.0f*b);
    return 0.50f*(a-0.5f)*(1.0f-smoothstep(0.08f,0.30f,width))+
           0.34f*(b-0.5f)*(1.0f-smoothstep(0.03f,0.11f,width))+
           0.28f*(c-0.5f)*(1.0f-smoothstep(0.012f,0.038f,width));
}
float sea_foam(IMAGE field,float2 xz,float jacobian,float fade,float width){
    float crest=1.0f-smoothstep(0.13f,0.54f,jacobian);
    float mass=local_water(field,xz,768).x;
    float density=crest+mass*clamp(1.28f-0.68f*jacobian,0.35f,0.92f);
    if(density>0.001f && width<0.30f){
        float4 flow=FETCH(field,int2(1,1024));
        float phase=flow.z*0.41f;
        float t=phase-floor(phase),u=t-0.5f;
        float detail=MIX(foam_pattern(xz-flow.xy*(u/0.41f)+13.7f,width),
                         foam_pattern(xz-flow.xy*(t/0.41f),width),1.0f-abs(u*2.0f));
        density*=MIX(smoothstep(-0.24f,0.21f,detail+0.33f*density-0.09f)*1.5f,1.0f,smoothstep(0.19f,0.30f,width));
    }
    return (1.0f-exp(-1.55f*density))*fade;
}
// Sample each periodic field in world metres. The Jacobian and slopes
// share the exact displacement phase used for the camera intersection.
struct WaveTap {float4 field; float variance;};
WaveTap wave_moments(IMAGE field,float2 at_xz,int band){
    float scale=band==0?1.0f:(band==1?8.0f:64.0f);
    float2 st=at_xz*scale;
    int2 lo=int2(floor(st));
    float2 f=st-floor(st);
    int l=lo.x&255,r=(lo.x+1)&255,t=(lo.y&255)+band*256,b=((lo.y+1)&255)+band*256;
    float4 a=FETCH(field,int2(l,t)),c=FETCH(field,int2(l,b));
    float4 u=FETCH(field,int2(r,t)),v=FETCH(field,int2(r,b));
    WaveTap tap;
    tap.field=MIX(MIX(a,u,f.x),MIX(c,v,f.x),f.y);
    // Reuse the four slope samples. Excess second moment accounts for
    // subpixel waves whose mean normal is flat but whose reflection is not.
    float e=MIX(MIX(dot(a.yz,a.yz),dot(u.yz,u.yz),f.x),
                MIX(dot(c.yz,c.yz),dot(v.yz,v.yz),f.x),f.y);
    tap.variance=max(0.0f,e-dot(tap.field.yz,tap.field.yz));
    return tap;
}
float4 wave_band(IMAGE field,float2 xz,int band){
    return wave_moments(field,xz,band).field;
}
WaveTap wave_filtered(IMAGE field,float2 xz,float footprint,float2 major){
    float4 flat_sea=float4(0,0,0,1);
    WaveTap tap;
    tap.field=flat_sea;
    tap.variance=0.0f;
    float3 shutter=FETCH(field,int2(2,1024)).xyz;
    for(int i=0;i<3;i++){
        float diameter=footprint*(i==0?1.0f:(i==1?8.0f:64.0f));
        if(diameter>=6.0f)break;
        float fade=1.0f-smoothstep(0.96f,6.0f,diameter);
        // At grazing angles a pixel spans more wavelengths along the view
        // than across it. Integrate slopes along that axis, without erasing
        // transverse detail or moving the geometric crossing of the water.
        float2 offset=major*smoothstep(0.45f,1.5f,diameter);
        WaveTap band=wave_moments(field,xz-offset,i);
        if(dot(offset,offset)>0.0f){
            WaveTap other=wave_moments(field,xz+offset,i);
            float2 ds=other.field.yz-band.field.yz;
            band.variance=0.5f*(band.variance+other.variance)+0.25f*dot(ds,ds);
            band.field=0.5f*(band.field+other.field);
        }
        // Preserve the instantaneous crossing. Unresolved wave slopes
        // contribute to the optical lobe instead of aliasing into glints.
        float gain=shutter[i];
        float lost=1.0f-gain*gain;
        tap.variance+=lost*fade*fade*0.5f*(dot(band.field.yz,band.field.yz)+band.variance);
        band.field.yz*=gain;
        band.variance*=gain*gain;
        tap.field+=(band.field-flat_sea)*fade;
        tap.variance+=band.variance*fade*fade*saturate(diameter*diameter);
    }
    if(footprint<1.5f && FETCH(field,int2(3,1024)).z>0.0f){
        float step_m=FETCH(field,int2(0,1024)).z;
        float2 x=float2(step_m,0.0f),z=x.yx;
        float2 slope=float2(shallow_height(field,xz+x)-shallow_height(field,xz-x),
                            shallow_height(field,xz+z)-shallow_height(field,xz-z));
        float fade=1.0f-smoothstep(0.45f,1.5f,footprint);
        tap.field.xyz+=fade*float3(shallow_height(field,xz),slope/(2.0f*step_m));
    }
    return tap;
}
float4 wave_at(IMAGE field,float2 xz,float footprint){
    return wave_filtered(field,xz,footprint,float2(0,0)).field;
}
// One definition for optical shading and secondary-ray dispatch. x is the
// visible ray distance (zero means occluded), yz the footprint and fade.
float3 wave_interface(IMAGE waves,float4 sea,float3 eye,float3 ray,float rows,float opaque,float side){
    float cosine=-side*ray.y;
    if(cosine<=1.e-6f)return float3(0,0,0);
    float mean_t=max(0.0f,side*(eye.y-sea.x)/cosine);
    if(opaque<mean_t && (mean_t-opaque)*cosine>max(1.0f,sea.z*0.35f))return float3(0,0,0);
    // Infinite projected surface. Refine the mean-plane crossing against
    // the low and middle bands, reducing height variation near the horizon.
    // The footprint stretches toward the horizon. Use its geometric
    // mean so unresolved wave bands fade instead of aliasing as foam.
    float footprint=mean_t/(max(rows,1.0f)*sqrt(max(cosine,0.004f)));
    float amplitude=smoothstep(0.004f,0.045f,cosine);
    float hit=mean_t;
    if(amplitude>0.0f && footprint<6.0f){
        for(int k=0;k<5;k++){
            float2 pos=eye.xz+ray.xz*hit;
            float height=wave_band(waves,pos,0).x*(1.0f-smoothstep(0.96f,6.0f,footprint));
            if(footprint<0.75f)
                height+=wave_band(waves,pos,1).x*(1.0f-smoothstep(0.12f,0.75f,footprint));
            if(footprint<1.5f && FETCH(waves,int2(3,1024)).z>0.0f)
                height+=shallow_height(waves,pos)*(1.0f-smoothstep(0.45f,1.5f,footprint));
            float residual=hit-mean_t+side*height*amplitude/cosine;
            hit=max(0.0f,hit-residual*0.6f);
        }
    }
    if(opaque<=hit)return float3(0,0,0);
    return float3(hit,footprint,amplitude);
}
float3 wave_crossing(IMAGE waves,float4 sea,float3 eye,float3 ray,float rows,float opaque){
    return wave_interface(waves,sea,eye,ray,rows,opaque,1.0f);
}
float4 prior_wave(IMAGE field,float2 st){
    int2 lo=int2(floor(st));
    float2 f=st-floor(st);
    int l=lo.x&255,r=(lo.x+1)&255,t=(lo.y&255)+1025,b=((lo.y+1)&255)+1025;
    return MIX(MIX(FETCH(field,int2(l,t)),FETCH(field,int2(r,t)),f.x),
               MIX(FETCH(field,int2(l,b)),FETCH(field,int2(r,b)),f.x),f.y);
}
// Guide depth is always current. Only the point projected by the previous
// camera follows the orbital drift and previous wave amplitudes.
float3 previous_water(IMAGE field,float3 pos,float width,float fade,float level){
    if(width>=6.0f)return pos;
    float2 old=pos.xz+prior_wave(field,pos.xz).zw*fade;
    float h=prior_wave(field,old).x*(1.0f-smoothstep(0.96f,6.0f,width));
    if(width<0.75f)h+=prior_wave(field,old*8.0f).y*(1.0f-smoothstep(0.12f,0.75f,width));
    if(width<1.5f && FETCH(field,int2(3,1024)).z>0.0f)
        h+=local_water(field,old,768).w*(1.0f-smoothstep(0.45f,1.5f,width));
    return float3(old.x,level+h*fade,old.y);
}
float3 wave_normal(float4 field,float fade){
    return normalize(MIX(float3(0,1,0),normalize(float3(-field.y,1,-field.z)),fade));
}
