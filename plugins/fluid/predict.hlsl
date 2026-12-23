[numthreads(8,8,1)]
void predict(uint2 id:SV_DispatchThreadID) {
    int2 i=id;
    if (i.y>=pitch*levels) return;
    if (!live(i)) {dst[i]=0;return;}
    int2 c=column(i);
    float3 p=particle(pos[i],i), v=velocityAt(vel[i],i);
    v.xy=lerp(v.xy,current(c).xy,saturate(dt*3));
    v.z += dt*(-g + bed[c].z*length(v.xy)*g);
    float3 next=p+v*(dt/dx);
    // Boundary pressure from the depth-integrated interior below the band.
    next.z=lerp(next.z,center(i).z,saturate(dt*6));
    dst[i]=float4(confine(next,i),1);
}
