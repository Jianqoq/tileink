// PIC velocity and FLIP grid delta use exactly the same support.
// The other three output layers are the local APIC affine matrix.
[numthreads(8,8,1)]
void gather(uint2 id:SV_DispatchThreadID) {
    if(id.y>=pitch*levels) return;
    int2 i=id, stepY=int2(0,pitch*levels);
    if(!live(i)){
        [unroll] for(int l=0;l<4;l++) dst[i+l*stepY]=0;
        return;
    }
    float3 p=particle(pos[i],i), pic=0, change=0, variance=0, mean=0;
    float3x3 moment=0;
    float mass=0;
    [loop] for(int k=0;k<levels;k++)
    [loop] for(int y=-1;y<=1;y++)
    [loop] for(int x=-1;x<=1;x++){
        int2 j=at(column(i)+int2(x,y),k);
        if(j.x<0) continue;
        float4 next=grid1[j];
        if(next.w==0) continue;
        float3 d=center(j)-p;
        float w=weight(d.x)*weight(d.y)*weight(d.z);
        pic+=w*next.xyz;
        change+=w*(next.xyz-grid0[j].xyz);
        mean+=w*d;
        variance+=w*d*d;
        [unroll] for(int axis=0;axis<3;axis++) moment[axis]+=w*d*next[axis];
        mass+=w;
    }
    mass=max(mass,1.e-5);
    pic/=mass;
    float3 flipV=velocityAt(vel[i],i)+change/mass;
    dst[i]=float4(lerp(pic,flipV,flipRatio),1);
    float3 inv=rcp(max(.025*mass,variance-mean*mean/mass));
    [unroll] for(int axis=0;axis<3;axis++)
        dst[i+(axis+1)*stepY]=float4((moment[axis]-mean*pic[axis])*inv,1);
}
