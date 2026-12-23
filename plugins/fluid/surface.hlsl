float rise(int2 c) {
    return water[c].x+bed[c].x-bed[c].y;
}
[numthreads(8,8,1)]
void reconstruct(uint2 id:SV_DispatchThreadID) {
    if(any(id>=uint2(dims))) return;
    int2 c=id;
    int2 j=at(c,0);
    if(j.x<0 || water[c].x<=.001){dst[c]=0;return;}
    float4 m=pos[j];
    float displacement=rise(c);
    float3 motion=vel[j].xyz;
    float residual=(m.z-center(j).z)*dx;
    float activity=saturate(bed[c].z+water[c].w+abs(motion.z)*.25);
    // The column mass comes from SWE. Particles provide the sub-cell residual.
    displacement+=residual*activity;
    dst[c]=float4(clamp(displacement,-dx,dx),water[c].x,
                  saturate(water[c].w+max(0,motion.z)*.18),1);
}
