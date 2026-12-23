[numthreads(8,8,1)]
void deposit(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    if(!live(i)){dst[i]=0;return;}
    float3 a=center(i), sum=0;
    float mass=0;
    int2 stepY=int2(0,pitch*levels);
    [loop] for(int k=0;k<levels;k++)
    [loop] for(int y=-1;y<=1;y++)
    [loop] for(int x=-1;x<=1;x++){
        int2 j=at(column(i)+int2(x,y),k);
        if(j.x<0) continue;
        if(!live(j)) continue;
        float3 d=a-particle(pos[j],j);
        float w=weight(d.x)*weight(d.y)*weight(d.z);
        float3 u=velocityAt(vel[j],j);
        u+=float3(dot(vel[j+stepY].xyz,d), dot(vel[j+2*stepY].xyz,d), dot(vel[j+3*stepY].xyz,d));
        sum+=w*u;
        mass+=w;
    }
    dst[i]=float4(mass>1.e-6 ? sum/max(mass,1.e-6) : current(column(i)),mass);
}
