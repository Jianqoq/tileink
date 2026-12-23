[numthreads(8,8,1)]
void project(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    if(!live(i)){dst[i]=0;return;}
    int2 c=column(i), x=int2(1,0), y=x.yx;
    int k=layer(i);
    float3 gradient=float3(phi(i,c+x,k)-phi(i,c-x,k),
                           phi(i,c+y,k)-phi(i,c-y,k),
                           phi(i,c,k-1)-phi(i,c,k+1))*.5;
    float3 v=forced(i)-gradient;
    if(k==levels-1 || water[c].x/dx<=k+1) v.z=0;
    dst[i]=float4(v,1);
}
