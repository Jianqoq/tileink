// Each cell stores the scattering source and local extinction. Reproject
// these quantities before front-to-back integration, never optical depth
// accumulated along the previous eye ray.
struct Medium{
    float4x4 previous;
    float4 eye;
    float4 spheres[4];
    float4 densities;
    float4 lights[48];
    float4 info;
};
float scattering_phase(float mu){
    return 0.84f/(12.56637f*pow(max(1.16f-0.8f*mu,0.01f),1.5f));
}
float3 incident_fog(Params cfg,Medium fog,float3 world,float3 dir,float visibility){
    float3 color=cfg.energy.xyz*visibility*scattering_phase(dot(dir,cfg.light.xyz));
    for(int i=0;i<int(fog.info.x);i++){
        float4 source=fog.lights[3*i],power=fog.lights[3*i+1];
        float3 towards=source.xyz;
        if(source.w>0.0f){
            float3 v=source.xyz-world;
            float d=length(v);
            if(d>=source.w)continue;
            towards=v/max(0.001f,d);
            float r=d/source.w;
            float fade=1.0f-r*r*r*r;
            power.rgb*=fade*fade/max(0.0625f,d*d);
            if(power.w>=0.0f){
                float4 cone=fog.lights[3*i+2];
                float spot=saturate((-dot(towards,cone.xyz)-cone.w)/max(1.0e-6f,power.w-cone.w));
                power.rgb*=spot*spot;
            }
        }
        color+=power.rgb*scattering_phase(dot(dir,towards));
    }
    return color;
}
