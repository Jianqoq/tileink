// Absorption along the refracted water path.
float3 water_transmission(float3 source,float3 bottom,float3 absorption,float distance_m){
    float3 trans=exp(-absorption*distance_m);
    return MIX(source*water_albedo(0.0f),bottom,trans)*(AIR_TO_WATER*AIR_TO_WATER);
}
float3 water_interface_radiance(float3 source,float3 transmitted_light,float3 reflected,
                                float fresnel,float foam){
    return MIX(MIX(transmitted_light,reflected,fresnel),source*0.8f,foam);
}

// Smoothly approach the sky at grazing angles.
float water_horizon_weight(float cosine){
    return smoothstep(0.0f,0.022f,cosine);
}
float3 water_horizon_direction(float3 ray){
    return normalize(float3(ray.x,0.0001f,ray.z));
}
