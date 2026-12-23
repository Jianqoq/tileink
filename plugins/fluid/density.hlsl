// Position-based fluids. Poly6 density, spiky gradients and regularised
// Lagrange multipliers. Free-surface particles resist compression only.
[numthreads(8,8,1)]
void density(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if(i.y>=pitch*levels) return;
    if(!live(i)){dst[i]=0;return;}
    float3 p=pos[i].xyz, grad=0;
    float rho=0, norm2=0;
    [loop] for(int k=0;k<levels;k++)
    [loop] for(int y=-2;y<=2;y++)
    [loop] for(int x=-2;x<=2;x++){
        int2 j=at(column(i)+int2(x,y),k);
        if(j.x<0) continue;
        float4 b=pos[j];
        float3 d=p-b.xyz;
        float r=length(d);
        if(b.w<=0 || r>=1.5) continue;
        rho+=.40752*pow(max(0,1-r*r/2.25),3.);
        float3 a=-1.25752*(1.5-r)*(1.5-r)*d/max(.0001,r);
        grad+=a;
        norm2+=dot(a,a);
    }
    float compression=max(0,rho/.80-1);
    dst[i]=float4(-compression/(norm2+dot(grad,grad)+.015),rho,0,1);
}
