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
        tap.field+=(band.field-flat_sea)*fade;
        tap.variance+=band.variance*fade*fade*saturate(diameter*diameter);
    }
    return tap;
}
float4 wave_at(IMAGE field,float2 xz,float footprint){
    return wave_filtered(field,xz,footprint,float2(0,0)).field;
}
// One definition for optical shading and secondary-ray dispatch. x is the
// visible ray distance (zero means occluded), yz the footprint and fade.
float3 wave_crossing(IMAGE waves,float4 sea,float3 eye,float3 ray,float rows,float opaque){
    float cosine=-ray.y;
    float mean_t=(eye.y-sea.x)/max(cosine,1e-6f);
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
            float residual=hit-mean_t+height*amplitude/cosine;
            hit=max(0.0f,hit-residual*0.6f);
        }
    }
    if(opaque<=hit)return float3(0,0,0);
    return float3(hit,footprint,amplitude);
}
float3 wave_normal(float4 field,float fade){
    return normalize(MIX(float3(0,1,0),normalize(float3(-field.y,1,-field.z)),fade));
}
