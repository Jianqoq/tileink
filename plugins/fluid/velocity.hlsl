[numthreads(8,8,1)]
void velocity(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    if(!live(i)){dst[i]=0;return;}
    float3 difference=nextPos[i].xyz-particle(pos[i],i);
    float3 v=difference*(dx/dt);
    if(all(nextPos[i].xyz==center(i)) || any(abs(difference)>.48)) v=current(column(i));
    dst[i]=float4(v,1);
}
