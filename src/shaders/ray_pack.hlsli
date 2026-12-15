// REBLUR receives incident radiance in YCoCg and normalized hit distance.
// Normalization matches the default A/B/C parameters for the integration.
float4 pack_radiance(float4 light,float z,float r){
    float y=dot(light.rgb,float3(0.25f,0.5f,0.25f));
    float weight=(1.0f-exp2(-200.0f*r*r))*sqrt(r);
    float range=(3.0f+0.1f*z)*(20.0f-19.0f*weight);
    float distance01=light.w<=0.0f?1.0f:clamp(light.w/range,0.0001f,1.0f);
    return float4(y,0.5f*(light.r-light.b),light.g-y,distance01);
}
