// The input is piecewise constant over longitude / latitude texels.
// Integrate on a stratified equal-area grid, with no camera or frame seed.
float3 rgb=0;
[unroll]for(uint j=0u;j<4u;j++){
    [unroll]for(uint i=0u;i<4u;i++){
        float2 uv=(float2(p)+(float2(i,j)+0.5f)*0.25f)/float(TI_ENV_SIDE);
        float3 v=ti_env_direction(uv);
        float2 angles=float2(frac(atan2(v.z,v.x)*0.1591549430918953f),acos(v.y)*0.3183098861837907f);
        uint2 texel=min(settings.region.zw-1u,uint2(angles*float2(settings.region.zw)));
        rgb+=TI_LOAD(radiance,texel).xyz*(1.0f/16.0f);
    }
}
TI_STORE(p,float4(rgb,0.5f*(ti_luma(rgb)+dot(rgb,float3(1,1,1)/3.0f))));
}
