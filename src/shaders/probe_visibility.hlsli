// Blend directional moments only after testing each axial travel. An
// adjacent open lobe must not make a thin wall transparent at a diagonal.
// Remove the point mass of misses at normalized distance one. The hit
// fraction caps the rejection so openings still transmit irradiance.
float2 blocker_depth(float3 m){
    return m.z>1.e-4f?saturate((m.xy-(1.0f-m.z))/max(1.e-4f,m.z)):m.xy;
}
float axial_visibility(float3 moments,float travel,float weight){
    float d=max(0.0f,travel-moments.x);
    float v=max(1.e-6f,moments.y-moments.x*moments.x);
    float2 hit=blocker_depth(moments);
    float gap=max(0.0f,travel-hit.x);
    float reject=saturate(moments.z)*gap*gap/(max(1.e-6f,hit.y-hit.x*hit.x)+gap*gap);
    return saturate(1.0f-min(1.0f,3.0f*weight)*max(reject,d*d/(v+d*d)));
}
