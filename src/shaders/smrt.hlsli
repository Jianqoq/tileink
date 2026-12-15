// Explicit lane selection keeps DXIL from materializing an addressable
// thread-local array for each inlined shadow lookup.
float shadow_lane(float4 v,int i){
    return i<2?(i==0?v.x:v.y):(i==2?v.z:v.w);
}
float tap_weight(float3 v,int i){
    return i==0?v.x:(i==1?v.y:v.z);
}
// A flat receiver has depth derivative 1 / cos(theta). On a convex
// arc the tangent plane diverges at grazing incidence. The change in
// squared cosine over one texel is about twice curvature times distance.
// Regularize by that footprint so the derivative crosses zero continuously.
float receiver_gradient(float incidence,float bend){
    if(bend<=0.0f)return sign(incidence)/max(1e-4f,abs(incidence));
    return incidence/max(1e-8f,incidence*incidence+2.0f*bend);
}
// At a grazing angle a convex surface bends outside the finite PCF
// footprint. Lift only those receivers along the interpolated normal.
// Clamp to 1.5 texels (quadratic support) and one fifth of the local
// curvature radius so coarse cascades do not detach small nearby blockers.
float receiver_lift(float bend,float incidence){
    if(bend<=0.0f)return 0.0f;
    float grazing=1.0f-smoothstep(0.12f,0.68f,abs(incidence));
    return min(1.5f,0.20f/bend)*grazing*smoothstep(0.0f,0.002f,bend);
}
// March stratified rays toward a finite solar disk using the nearest
// blocker stored in this projection. Distance is measured along light Z.
// The last interval includes distant casters past the padded XY footprint.
// This is a single-layer approximation, not a scene ray query.
// Return visibility and the largest inferred penumbra radius in texels.
// A contact narrower than a texel still needs spatial reconstruction.
float2 trace_sun(SMRT_IMAGE depth,int2 origin,int side,float2 center,float receiver,
                float2 slope,float dz,float tangent_radius,int rays){
    // A ray footprint below a texel cannot reveal a wider penumbra.
    // Spend the full disk budget only where the projected radius warrants it.
    float reach_max=max(0.0f,receiver)*tangent_radius/dz;
    rays=min(rays,max(2,int(ceil(min(16.0f,2.0f*reach_max)))));
    float visible=0.0f,penumbra=0.0f;
    float2 axis=float2(0.70710678f,0.70710678f);
    for(int i=0;i<rays;i++){
        float radius=sqrt((float(i)+0.5f)/float(rays));
        float angle=tangent_radius*radius;
        float reach=min(23.0f,max(0.0f,receiver)*angle/dz);
        int steps=clamp(int(ceil(reach)),1,16);
        float step_size=reach/float(steps);
        // Track the crossing between consecutive depth samples. A steep
        // blocker can cross an entire step without either centre hitting it.
        float previous=-1.0f;
        float open=1.0f;
        for(int j=0;j<steps;j++){
            float travel=(float(j)+0.5f)*step_size;
            int2 p=int2(floor(center+axis*travel+0.5f));
            float prior=previous;
            previous=-1.0f;
            float z=shadow_depth(depth,origin,side,p);
            // A texel on the receiver's own plane cannot block a ray
            // leaving that plane. Use the tap centre for this test, then
            // correct only the sub-texel origin for the ray intersection.
            float separation=receiver+dot(slope,float2(p)-center)-z;
            if(z>1.0f||separation<=0.0f)continue;
            float gap=separation-dot(slope,axis)*travel;
            if(gap<=0.0f)continue;
            // A foreground blocker belongs to this step only when its
            // parallax along the sampled ray places it at this tap.
            float offset=min(reach,gap*angle/dz);
            previous=offset;
            // Accept a sign change even on steep faces. Restrict the
            // interpolation to the two adjacent sample intervals.
            bool crossed=prior>travel-step_size && offset<travel &&
                prior<=travel+0.5f*step_size && offset>=travel-1.5f*step_size;
            if(crossed||abs(offset-travel)<=0.5f*step_size+0.0001f){
                penumbra=max(penumbra,gap*tangent_radius/dz);
                open=0.0f;
                break;
            }
        }
        visible+=open;
        axis=float2(-0.73736888f*axis.x-0.67549029f*axis.y,0.67549029f*axis.x-0.73736888f*axis.y);
    }
    float v=visible/float(rays);
    // A binomial variance estimate bounds the contribution of a local,
    // slope-corrected spatial estimate. Never blur unanimous visibility.
    if(penumbra>0.75f && v>0.0f && v<1.0f){
        float sum=0.0f;
        float spread=min(1.5f,penumbra*0.5f);
        for(int k=0;k<4;k++){
            float2 d=float2((k&1)!=0?1.0f:-1.0f,k>1?1.0f:-1.0f);
            int2 p=int2(floor(center+d*spread+0.5f));
            float z=receiver+dot(slope,float2(p)-center);
            sum+=step(z,shadow_depth(depth,origin,side,p));
        }
        v+=(0.25f*sum-v)*min(0.25f,4.0f*v*(1.0f-v)/float(rays));
    }
    return float2(v,penumbra);
}
#undef SMRT_IMAGE
