[numthreads(8,8,1)]
void correct(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    if(!live(i)){dst[i]=0;return;}
    float3 p=pos[i].xyz, delta=0;
    [loop] for(int k=0;k<levels;k++)
    [loop] for(int y=-2;y<=2;y++)
    [loop] for(int x=-2;x<=2;x++){
        int2 j=at(column(i)+int2(x,y),k);
        if(j.x<0) continue;
        float4 b=pos[j];
        float3 d=p-b.xyz;
        float r=length(d);
        if(b.w<=0 || r>=1.5) continue;
        delta-=(lagrange[i].x+lagrange[j].x)*1.25752*(1.5-r)*(1.5-r)*d/max(.0001,r);
    }
    dst[i]=float4(confine(p+delta*.8,i),1);
}
