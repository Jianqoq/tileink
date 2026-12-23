// Compare the noisy sample with the reconstructed estimate in linear light.
// Each cell stores the signed residual, its second moment, the sum of
// sqrt(luminance) and that sum weighted by reflectance. These describe the
// support for redistributing a missing (or excess) low-frequency signal.
#if MEASURE
Texture2D<float4> samples:register(t0);
Texture2D<float4> guide:register(t1);
Texture2D<float4> estimate:register(t2);
Texture2D<float4> specular:register(t3);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> stats:register(u4);
groupshared float4 bins[64];
[numthreads(8,8,1)]
void measure(uint2 block:SV_GroupID,uint2 local:SV_GroupThreadID,uint lane:SV_GroupIndex){
    uint w,h; samples.GetDimensions(w,h);
    float4 s=0;
    [unroll]for(uint j=0;j<RR_CELL;j+=8){
        [unroll]for(uint i=0;i<RR_CELL;i+=8){
            uint2 q=block*RR_CELL+local+uint2(i,j);
            // The resolve copies marked emissive / coverage samples verbatim.
            if(q.x>=w||q.y>=h)continue;
            float4 albedo=guide[q];
            if(albedo.w>0)continue;
            const float3 luma=float3(.2126,.7152,.0722);
            float y=dot(estimate[q].rgb,luma);
            float rho=saturate(dot(albedo.rgb+specular[q].rgb,luma));
            float delta=rho>0 ? dot(samples[q].rgb,luma)-y : 0;
            float root=sqrt(max(y,0));
            s+=float4(delta,delta*delta,root,root*rho);
        }
    }
    bins[lane]=s;
    [unroll]for(uint step=32;step>0;step>>=1){
        GroupMemoryBarrierWithGroupSync();
        if(lane<step)bins[lane]+=bins[lane+step];
    }
    if(lane==0) stats[block]=bins[0];
}
#else
Texture2D<float4> stats:register(t0);
#ifdef __spirv__
[[vk::image_format("r32f")]]
#endif
RWTexture2D<float> residual:register(u1);
[numthreads(8,8,1)]
void fit(uint2 p:SV_DispatchThreadID){
    uint w,h;stats.GetDimensions(w,h);
    if(p.x>=w||p.y>=h)return;
    float4 s=0;
    // Tent support overlaps cell boundaries. Weight squared residuals
    // by the square of the corresponding sample weight.
    float cells=0;
    const int radius=3;
    [loop]for(int j=-radius;j<=radius;j++){
        [unroll]for(int i=-radius;i<=radius;i++){
            int2 q=int2(p)+int2(i,j);
            if(all(q>=0)&&all(q<int2(w,h))){
                float a=(radius+1-abs(i))*(radius+1-abs(j));
                float4 v=stats[q];
                cells+=v.x*v.x*a*a;
                s+=v*float4(a,a*a,a,a);
            }
        }
    }
    // A large residual in one path (firefly) or one cell (moving
    // silhouette) must not change the illumination of its neighbours.
    // Use the squared signal/noise ratio at both scales. Fade in over
    // 6..8 residual standard errors and 9..16 effective agreeing cells.
    // These are conservative confidence estimates, not independent
    // samples: the SDK is free to reuse both spatial and temporal data.
    float signal=s.x*s.x;
    float confidence=smoothstep(36,64,signal/max(s.y,1e-20f))
                    *smoothstep(9,16,signal/max(cells,1e-20f));
    // Regularize regions with little reconstructed light relative to
    // noise. Without support there is no reliable colour to recover.
    // Cauchy-Schwarz bounds the sum of Y from below using sum(sqrt(Y)).
    const float side=RR_CELL*(radius+1)*(radius+1);
    float support=s.z*s.z/(side*side);
    confidence*=support*support/max(support*support+4*s.y,1e-20f);
    // Project the residual onto sqrt(Y) * reflectance. Use a cell mean
    // for reflectance so jittered coverage cannot toggle the correction
    // at individual leaf edges. The final resolve interpolates this field.
    float4 center=stats[p];
    residual[p]=confidence*s.x*center.w/max(s.w*center.z,1e-20f);
}
#endif
