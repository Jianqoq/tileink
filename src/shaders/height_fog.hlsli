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

// Integrate extinction analytically. Factor out the denser endpoint to
// avoid overflowing for long descending rays. Near horizontal, use the
// series for (1-exp(-x))/x to avoid cancellation.
float3 height_fog(Params cfg,float3 dir,float range,float3 color,IMAGE sky,IMAGE shadows,float jitter){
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
    if(cfg.tiles.w!=0.0f){
        // Stratify by lost transmittance instead of distance. Each sample
        // carries equal weight, even on a kilometres-long ray to the sky.
        float sigma=cfg.strength.w*exp(clamp(eye_log,-80.0f,40.0f));
        float sum=0.0f;
        int samples=int(cfg.tiles.w);
        float inv=1.0f/cfg.tiles.w;
        float shift=clamp(jitter,0.01f,0.99f);
        float log_sigma=eye_log+log(cfg.strength.w);
        for(int i=0;i<samples;i++){
            float u=(float(i)+shift)*inv;
            float tau=-log(1.0f-u*opacity);
            float t;
            if(x<0.001f)t=distance_m*tau/max(depth,1e-20f);
            else if(k<0.0f)t=(log_sigma-log(sigma-k*tau))/k;
            else t=-log(max(1.0f-k*tau/sigma,1e-8f))/k;
            sum+=sun_visibility(cfg,cfg.eye.xyz+dir*clamp(t,0.0f,distance_m),shadows,false);
        }
        visible=sum*inv;
    }
    float3 source=fog_ambient(cfg,sky)+phase*cfg.energy.xyz*visible;
    return MIX(color,source,opacity);
}
