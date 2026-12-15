// Local exponential height fog, in world metres. Use a finite horizon for
// the local layer so arbitrarily thin haze does not obscure the entire sky.
#define FOG_RANGE 20000.0f

// The diffuse atlas stores irradiance / pi. Opposing samples around the
// poles cancel the small angular offset of the first and last texel rows.
// This two-hemisphere approximation follows HDRI, cloud and daylight energy.
float3 fog_ambient(Params cfg,IMAGE sky){
    if(cfg.sky.z<=0.0f)return float3(0,0,0);
    float3 up=FETCH(sky,int2(256,256)).rgb+FETCH(sky,int2(288,256)).rgb;
    float3 down=FETCH(sky,int2(256,287)).rgb+FETCH(sky,int2(288,287)).rgb;
    return (up+down)*(0.25f*cfg.sky.z);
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
// The guide packs logarithmic eye-ray samples in row-major order.
float medium_visibility(Params cfg,IMAGE rays,float2 uv,float range){
    float4 g=cfg.visibility_grid;
    if(g.z==0.0f)return 1.0f;
    uint2 cell=uint2(min(uv*g.xy,g.xy-1.0f));
    uint layer=uint(clamp(log2(1.0f+range)*g.z/g.w,0.0f,g.z-1.0f));
    uint index=(cell.x+cell.y*uint(g.x))*uint(g.z)+layer;
    return FETCH(rays,int2(index%uint(cfg.extent.x),index/uint(cfg.extent.x))).w;
}
// Integrate extinction analytically. Factor out the denser endpoint to
// avoid overflowing for long descending rays. Near horizontal, use the
// series for (1-exp(-x))/x to avoid cancellation.
float3 height_fog(Params cfg,IMAGE volume_map,int2 pixel,float3 dir,float range,float3 color,IMAGE sky,IMAGE shadows,float jitter){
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

    float mu=dot(dir,cfg.light.xyz);
    float phase=0.84f/(12.56637f*pow(max(1.16f-0.8f*mu,0.01f),1.5f));
    float visible=1.0f;
    if(cfg.visibility_grid.z>0.0f){
        // Equal increments of lost transmittance handle steep height gradients.
        float sum=0.0f;
        float sigma=cfg.strength.w*exp(clamp(eye_log,-80.0f,40.0f));
        int count=int(cfg.visibility_grid.z);
        for(int i=0;i<count;i++){
            float u=(float(i)+clamp(jitter,0.01f,0.99f))/float(count);
            float tau=-log(1.0f-u*opacity);
            float t=x<0.001f?distance_m*tau/max(depth,1.e-20f):
                log(max(sigma,1.e-38f)/max(sigma-k*tau,1.e-38f))/k;
            sum+=medium_visibility(cfg,shadows,(float2(pixel)+0.5f)/cfg.extent.xy,clamp(t,0.0f,distance_m));
        }
        visible=sum/float(count);
    }
    float3 source=fog_ambient(cfg,sky)+phase*cfg.energy.xyz*visible;
    return MIX(color,source,opacity);
}
