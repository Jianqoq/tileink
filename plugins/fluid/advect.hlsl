[numthreads(8,8,1)]
void advect(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    if(!live(i)){dst[i]=0;return;}
    float3 p=particle(pos[i],i)+vel[i].xyz*(dt/dx);
    dst[i]=float4(confine(p,i),1);
}
