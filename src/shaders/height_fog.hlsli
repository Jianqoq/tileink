// Local exponential height fog, in world metres. Use a finite horizon for
// the local layer so arbitrarily thin haze does not obscure the entire sky.
#define FOG_RANGE 20000.0f

// Tint the medium from the sky background when one is available.
float3 fog_ambient(Params cfg,IMAGE sky){
 if(cfg.sky.z<=0.0f)return float3(0.64f,0.71f,0.8f);
 return environment_at(sky,float3(0,1,0));
}

// The froxel atlas stacks depth slices vertically. Clamp xy within a
// slice before interpolating so adjacent rows never leak across slices.
float4 volume_slice(IMAGE img,int2 dims,float2 xy,int z){
    if(z<0)return float4(0,0,0,1);
    float2 q=clamp(xy,float2(0,0),float2(dims-1));
    int2 a=int2(q),b=min(a+1,dims-1);
    float2 f=q-float2(a);
    a.y+=z*dims.y;b.y+=z*dims.y;
    return MIX(MIX(FETCH(img,a),FETCH(img,int2(b.x,a.y)),f.x),
               MIX(FETCH(img,int2(a.x,b.y)),FETCH(img,b),f.x),f.y);
}
float4 volume_at(IMAGE img,float4 dims,float2 uv,float layer){
    float2 xy=uv*dims.xy-0.5f;
    layer=clamp(layer,-1.0f,dims.z-1.0f);
    int z=int(floor(layer));
    return MIX(volume_slice(img,int2(dims.xy),xy,z),
               volume_slice(img,int2(dims.xy),xy,min(z+1,int(dims.z)-1)),layer-float(z));
}
// Integrate extinction analytically. Factor out the denser endpoint to
// avoid overflowing for long descending rays. Near horizontal, use the
// series for (1-exp(-x))/x to avoid cancellation.
float3 height_fog(Params cfg,IMAGE volume_map,int2 pixel,float3 dir,float range,float3 color,IMAGE sky){
    if(cfg.volume.z>0.0f){
        float layer=log2(1.0f+max(0.0f,range))*cfg.volume.z/cfg.volume.w;
        float4 fog=volume_at(volume_map,cfg.volume,(float2(pixel)+0.5f)/cfg.extent.xy,layer-1.0f);
        return fog.rgb+fog.a*color;
    }
    float distance_m=min(range,FOG_RANGE);
    float k=0.24f*dir.y;
    float x=abs(k)*distance_m;
    float column=x<0.001f ? 1.0f-0.5f*x : (1.0f-exp(-x))/x;
    float eye_log=-0.24f*cfg.eye.y;
    float dense_log=min(eye_log+max(0.0f,-k*distance_m),40.0f);
    float depth=cfg.strength.w*exp(dense_log)*distance_m*column;
    float opacity=1.0f-exp(-depth);
    if(opacity<=0.0f)return color;

float3 source=fog_ambient(cfg,sky);
    return MIX(color,source,opacity);
}
